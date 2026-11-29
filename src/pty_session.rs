//! One child process in a PTY, emulated by alacritty_terminal.

use std::ops::DerefMut;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg, State};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use alacritty_terminal::{Term, tty};
use anyhow::{Context, Result};

use crate::app_event::{AppEvent, SessionId};
use crate::latency_log::SLOW_SCREEN_LOCK;
use crate::logging::log;
use crate::pty_events::PtyEventProxy;
use crate::spawn_spec::SpawnSpec;

/// Size of a pane in cells, plus the pixel size of one cell (programs can ask for it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneSize {
    pub columns: u16,
    pub lines: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl PaneSize {
    pub fn window_size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.lines,
            num_cols: self.columns,
            cell_width: self.cell_width,
            cell_height: self.cell_height,
        }
    }

    fn term_size(&self) -> TermSize {
        TermSize::new(self.columns as usize, self.lines as usize)
    }
}

pub type EmulatedTerminal = Term<PtyEventProxy>;
type PtyThread = JoinHandle<(EventLoop<tty::Pty, PtyEventProxy>, State)>;

/// Signals sent, in order, to stop a child, with how long each gets to work.
/// SIGHUP is what a closing terminal sends; claude ignores it, so it escalates.
const STOP_ESCALATION: [(libc::c_int, &str, Duration); 3] = [
    (libc::SIGHUP, "SIGHUP", Duration::from_millis(300)),
    (libc::SIGTERM, "SIGTERM", Duration::from_millis(1500)),
    (libc::SIGKILL, "SIGKILL", Duration::from_millis(1000)),
];

/// The running child and the thread reading its PTY. The thread ends by itself
/// once the child exits, so "thread finished" means "child gone".
pub struct ChildProcess {
    label: String,
    pid: libc::pid_t,
    reader: PtyThread,
}

impl ChildProcess {
    fn has_exited(&self) -> bool {
        self.reader.is_finished()
    }

    /// Signals the child's whole process group (it is the leader of its own session).
    fn signal(&self, signal: libc::c_int) {
        // SAFETY: kill has no memory-safety preconditions.
        unsafe {
            libc::kill(-self.pid, signal);
        }
    }
}

/// Stops children the way a closing terminal would, escalating for programs
/// that ignore the hang-up. The PTYs keep being read meanwhile: a child that
/// can't flush its output to the terminal can't finish exiting.
pub fn stop_children(children: Vec<ChildProcess>) {
    for (signal, signal_name, grace) in STOP_ESCALATION {
        let running: Vec<&ChildProcess> = children
            .iter()
            .filter(|child| !child.has_exited())
            .collect();
        if running.is_empty() {
            break;
        }
        for child in &running {
            log(format!(
                "stopping {} (pid {}) with {signal_name}",
                child.label, child.pid
            ));
            child.signal(signal);
        }
        let deadline = Instant::now() + grace;
        while Instant::now() < deadline && !running.iter().all(|child| child.has_exited()) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    for child in children {
        if !child.has_exited() {
            log(format!(
                "{} (pid {}) is still running after SIGKILL",
                child.label, child.pid
            ));
            continue;
        }
        // Dropping the finished reader's result closes the PTY.
        let _ = child.reader.join();
    }
}

/// Stops `child` on its own thread. Joining the handle waits until it is gone.
pub fn stop_in_background(child: ChildProcess) -> JoinHandle<()> {
    std::thread::spawn(move || stop_children(vec![child]))
}

pub struct PtySession {
    pub id: SessionId,
    term: Arc<FairMutex<EmulatedTerminal>>,
    pty_loop: EventLoopSender,
    child: Option<ChildProcess>,
    size: PaneSize,
    /// `Some` once the process has ended. The inner value is the exit code, if any.
    pub exit: Option<Option<i32>>,
}

impl PtySession {
    pub fn spawn(
        id: SessionId,
        spec: &SpawnSpec,
        size: PaneSize,
        app_events: Sender<AppEvent>,
    ) -> Result<Self> {
        let proxy = PtyEventProxy::new(id, app_events);
        let config = Config {
            kitty_keyboard: true,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(
            config,
            &size.term_size(),
            proxy.clone(),
        )));
        if let Some(preface) = &spec.preface {
            // Safe to write directly: the PTY reader hasn't started yet.
            let mut parser: Processor = Processor::new();
            parser.advance(&mut *term.lock(), preface.as_bytes());
        }

        let options = tty::Options {
            shell: Some(tty::Shell::new(spec.program.clone(), spec.args.clone())),
            working_directory: Some(spec.cwd.clone()),
            drain_on_exit: false,
            env: spec.env.clone(),
        };
        let pty = tty::new(&options, size.window_size(), id)
            .with_context(|| format!("starting {}", spec.describe()))?;
        let pid = pty.child().id() as libc::pid_t;
        let event_loop = EventLoop::new(term.clone(), proxy, pty, false, false)
            .with_context(|| format!("starting the PTY reader for {}", spec.describe()))?;
        let pty_loop = event_loop.channel();
        let reader = event_loop.spawn();
        let child = ChildProcess {
            label: spec.display_command.clone(),
            pid,
            reader,
        };

        Ok(Self {
            id,
            term,
            pty_loop,
            child: Some(child),
            size,
            exit: None,
        })
    }

    /// The program's emulated screen. Waits while the PTY reader is parsing a
    /// batch of output; a wait long enough to be felt is logged.
    pub fn lock_screen(&self) -> impl DerefMut<Target = EmulatedTerminal> + '_ {
        let started = Instant::now();
        let screen = self.term.lock();
        let waited = started.elapsed();
        if waited > SLOW_SCREEN_LOCK {
            log(format!(
                "waited {} ms for session {}'s screen while its output was being read",
                waited.as_millis(),
                self.id
            ));
        }
        screen
    }

    pub fn size(&self) -> PaneSize {
        self.size
    }

    pub fn mode(&self) -> TermMode {
        *self.lock_screen().mode()
    }

    pub fn is_running(&self) -> bool {
        self.exit.is_none()
    }

    /// Sends bytes to the program as if typed. Ignored once the process has ended.
    pub fn write(&self, bytes: Vec<u8>) {
        if bytes.is_empty() || !self.is_running() {
            return;
        }
        let _ = self.pty_loop.send(Msg::Input(bytes.into()));
    }

    /// Input from the keyboard or a paste: like a real terminal, jump back to the
    /// live screen first, then send it.
    pub fn send_typed(&self, bytes: Vec<u8>) {
        self.scroll_view(Scroll::Bottom);
        self.write(bytes);
    }

    pub fn resize(&mut self, size: PaneSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.lock_screen().resize(size.term_size());
        let _ = self.pty_loop.send(Msg::Resize(size.window_size()));
    }

    pub fn scroll_view(&self, scroll: Scroll) {
        self.lock_screen().scroll_display(scroll);
    }

    /// How many lines the view sits above the live screen (0 when it shows live output).
    pub fn scrollback_offset(&self) -> usize {
        self.lock_screen().grid().display_offset()
    }

    /// Hands over the child so the caller can stop it (see [`stop_children`]).
    pub fn take_child(&mut self) -> Option<ChildProcess> {
        self.child.take()
    }
}

impl Drop for PtySession {
    /// A session dropped with its child still running stops it in the background.
    /// Nothing waits for that thread, so the app hands its closed processes to
    /// `App::stop_in_background` instead and waits for them before quitting.
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            stop_in_background(child);
        }
    }
}
