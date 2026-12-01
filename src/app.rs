//! App state and behaviour: which agents and terminals exist, which view is
//! shown, and what every key, click and PTY event does.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::TermMode;
use anyhow::{Result, bail};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};

use crate::agent_status::AgentActivity;
use crate::app_event::{AppEvent, SessionId};
use crate::claude_hooks::{SESSION_VAR, SOCKET_VAR};
use crate::clipboard::Clipboard;
use crate::host_colors::HostTerminalInfo;
use crate::input_encoding::{
    ReportAction, ReportButton, WheelDirection, encode_key, encode_mouse_report, encode_paste,
    encode_wheel_report,
};
use crate::latency_log::{LatencyLog, Typed};
use crate::logging::log;
use crate::mouse_selection::{ClickCounter, extend_selection, grid_point, start_selection};
use crate::paths::{directory_name, display_path, resolve_directory};
use crate::projects::{
    ProjectFolder, ProjectListing, ProjectStore, folder_holding, list_projects, project_folders,
};
use crate::prompt::{
    ConfirmAction, Confirmation, LinkChoice, LinkTerminalForm, NameEffect, NewAgentForm,
    NewAgentStep, NewTerminalForm, Prompt, PromptKind, PromptOutcome, TerminalField, TextField,
};
use crate::pty_session::{PaneSize, PtySession, stop_children, stop_in_background};
use crate::spawn_spec::{SpawnSpec, claude_spec, shell_spec};
use crate::terminal_view::CursorPlacement;
use crate::ui::layout::{pane_areas, screen_areas, shell_pane_size};
use crate::ui::{self, ClickTarget, PaneRegion};
use crate::workspace::{ItemId, ItemKind, Workspace};
use crate::worktree::{
    RepoWorktrees, check_new_branch, create_worktree_in_background, remove_worktree_in_background,
};

const SCROLL_LINES_PER_WHEEL_TICK: i32 = 3;
/// Used when the host terminal doesn't report its pixel size.
const FALLBACK_CELL_PIXELS: (u16, u16) = (8, 16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneFocus {
    /// The agent (or the standalone terminal).
    Main,
    /// One of the shells next to the agent.
    Shell(ItemId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Overview,
    Agent {
        agent: ItemId,
        focus: PaneFocus,
    },
    /// A terminal that isn't linked to any agent, full width.
    Terminal {
        terminal: ItemId,
    },
}

/// Everything a key or a click can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    ShowOverview,
    Open(ItemId),
    /// Jump to the agent that has been waiting on the user the longest.
    NextWaiting,
    /// Hide the alert banner for this agent until it needs input again.
    DismissAlert(ItemId),
    ToggleFocus,
    Focus(PaneFocus),
    NewAgent,
    NewTerminal,
    /// Pick an existing terminal to link to this agent.
    LinkTerminal(ItemId),
    Unlink(ItemId),
    Restart(ItemId),
    Close(ItemId),
    /// Start claude in this project folder (an index into `App::project_folders`),
    /// or show the agent already working there.
    ReopenFolder(usize),
    /// Ask to delete this project worktree's folder (an index into `App::project_folders`).
    RemoveWorktree(usize),
    Quit,
}

/// A row the overview's selection can be on, top to bottom: agents, project
/// folders, then the terminals strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverviewEntry {
    Item(ItemId),
    /// An index into `App::project_folders`.
    Folder(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessStatus {
    Running { since: Instant },
    Exited { code: Option<i32>, since: Instant },
    NotStarted,
}

pub struct Process {
    pub pty: PtySession,
    started_at: Instant,
    /// When the process ended, for "✕ exit 1 · 3m".
    exited_at: Option<Instant>,
}

/// An agent whose new worktree isn't ready yet; claude starts once it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeSetup {
    /// `main` is the main checkout of the repo the worktree goes into.
    Creating { branch: String, main: PathBuf },
    /// Git's message. The agent stays, showing it, until it's closed.
    Failed(String),
}

/// What every claude launch gets so its hooks reach this app.
pub struct ClaudeLaunch {
    /// The `--settings` JSON with dispatcher's hooks.
    pub settings_json: String,
    pub socket_path: PathBuf,
}

pub struct App {
    pub workspace: Workspace,
    pub processes: HashMap<ItemId, Process>,
    /// What each running agent is doing, from its hooks.
    pub activities: HashMap<ItemId, AgentActivity>,
    /// Alerts the user dismissed, keyed by agent, valid while its status hasn't changed.
    dismissed_alerts: HashMap<ItemId, Instant>,
    /// Which of an agent's shells is expanded in its side column (agent → terminal).
    expanded_shells: HashMap<ItemId, ItemId>,
    /// Agents waiting for their new worktree (or whose worktree failed).
    worktree_setups: HashMap<ItemId, WorktreeSetup>,
    /// The repos agents have been started in, saved in `~/.dispatcher/projects.json`.
    projects: ProjectStore,
    /// Each project's worktrees, as git last listed them.
    project_listings: Vec<ProjectListing>,
    /// Numbers each listing refresh, so a late, older one is dropped.
    projects_refresh: u64,
    /// Worktree folders git is deleting right now; they can't be reopened or removed again.
    removing_worktrees: HashSet<PathBuf>,
    claude_launch: ClaudeLaunch,
    pub view: View,
    pub prompt: Option<Prompt>,
    /// A message for the user (usually an error), shown until the next key press.
    pub notice: Option<String>,
    overview_selection: usize,
    host: HostTerminalInfo,
    screen: Rect,
    cell_pixels: (u16, u16),
    launch_dir: PathBuf,
    app_events: Sender<AppEvent>,
    clipboard: Clipboard,
    next_session_id: SessionId,
    click_targets: Vec<ClickTarget>,
    pane_regions: Vec<PaneRegion>,
    /// The pane that gets the mouse until the button is released.
    mouse_grab: Option<MouseGrab>,
    /// The pane showing dispatcher's selection highlight, cleared by the next
    /// click, key or paste.
    highlighted: Option<ItemId>,
    clicks: ClickCounter,
    /// `DISPATCHER_LOG_KEYS=1` logs every key and mouse event, to diagnose what
    /// the host terminal sends and where a press goes.
    log_keys: bool,
    /// `DISPATCHER_LOG_HOOKS=1` logs hook payloads (in the hook server) and window titles.
    log_hooks: bool,
    /// Follows every key to the screen and logs the slow ones.
    latency: LatencyLog,
    /// Closed or replaced processes still being stopped; `shutdown` waits for them.
    stopping: Vec<JoinHandle<()>>,
    pub should_quit: bool,
    pub fatal_error: Option<String>,
}

impl App {
    pub fn new(
        host: HostTerminalInfo,
        app_events: Sender<AppEvent>,
        clipboard: Clipboard,
        claude_launch: ClaudeLaunch,
        screen: Rect,
        launch_dir: &Path,
        projects: ProjectStore,
    ) -> Self {
        // Shown at once; their worktrees are filled in when git has listed them.
        let project_listings = projects
            .roots()
            .iter()
            .map(|root| ProjectListing::unlisted(root))
            .collect();
        let mut app = Self {
            workspace: Workspace::default(),
            processes: HashMap::new(),
            activities: HashMap::new(),
            dismissed_alerts: HashMap::new(),
            expanded_shells: HashMap::new(),
            worktree_setups: HashMap::new(),
            projects,
            project_listings,
            projects_refresh: 0,
            removing_worktrees: HashSet::new(),
            claude_launch,
            view: View::Overview,
            prompt: None,
            notice: None,
            overview_selection: 0,
            host,
            screen,
            cell_pixels: host_cell_pixels().unwrap_or(FALLBACK_CELL_PIXELS),
            launch_dir: launch_dir.to_path_buf(),
            app_events,
            clipboard,
            next_session_id: 0,
            click_targets: Vec::new(),
            pane_regions: Vec::new(),
            mouse_grab: None,
            highlighted: None,
            clicks: ClickCounter::default(),
            log_keys: std::env::var("DISPATCHER_LOG_KEYS").is_ok_and(|value| value == "1"),
            log_hooks: std::env::var("DISPATCHER_LOG_HOOKS").is_ok_and(|value| value == "1"),
            latency: LatencyLog::default(),
            stopping: Vec::new(),
            should_quit: false,
            fatal_error: None,
        };
        app.refresh_projects();
        app
    }

    pub fn handle(&mut self, event: AppEvent) {
        if let Some(report) = self.latency.report_finished_second(Instant::now()) {
            log(report);
        }
        match event {
            AppEvent::Input(input, read_at) => {
                let handled_at = Instant::now();
                let typed = self.handle_input(input);
                self.latency
                    .input(read_at, handled_at, handled_at.elapsed(), typed);
            }
            AppEvent::InputFailed(message) => {
                self.fatal_error = Some(format!("reading the keyboard failed: {message}"));
                self.should_quit = true;
            }
            AppEvent::Redraw(session, output_at) => self.latency.program_output(session, output_at),
            AppEvent::FrameWritten(written) => self.latency.frame_written(written),
            AppEvent::OutputFailed(message) => {
                self.fatal_error = Some(format!("writing to the terminal failed: {message}"));
                self.should_quit = true;
            }
            // No confirmation: the tab is closing, or someone asked dispatcher to stop.
            AppEvent::QuitSignal(signal) => {
                log(format!("got {signal}: stopping every process and quitting"));
                self.should_quit = true;
            }
            AppEvent::PtyWrite(session, bytes) => {
                if let Some(process) = self.process_for_session(session) {
                    process.pty.write(bytes);
                }
            }
            AppEvent::ColorRequest(session, index, format_reply) => {
                let host = self.host;
                if let Some(process) = self.process_for_session(session) {
                    let program_color = process.pty.lock_screen().colors()[index];
                    let color = program_color.unwrap_or_else(|| host.color_for_index(index));
                    process.pty.write(format_reply(color).into_bytes());
                }
            }
            AppEvent::TextAreaSizeRequest(session, format_reply) => {
                if let Some(process) = self.process_for_session(session) {
                    let reply = format_reply(process.pty.size().window_size());
                    process.pty.write(reply.into_bytes());
                }
            }
            AppEvent::ChildExited(session, code) => {
                if let Some(process) = self.process_for_session(session) {
                    // alacritty reports the exit twice (with and without a status); keep the status.
                    if process.pty.exit.is_none() {
                        log(format!("session {session} exited with {code:?}"));
                    }
                    if process.pty.exit.is_none() || code.is_some() {
                        process.pty.exit = Some(code);
                    }
                    process.exited_at.get_or_insert_with(Instant::now);
                }
            }
            AppEvent::Title(session, title, seen_at) => {
                if self.log_hooks {
                    log(format!("title from session {session}: {title:?}"));
                }
                if let Some(activity) = self
                    .item_for_session(session)
                    .and_then(|agent| self.activities.get_mut(&agent))
                {
                    activity.apply_title(&title, seen_at);
                }
            }
            AppEvent::ClaudeHook(session, event, sent_at) => {
                self.latency.hook();
                // Hooks from a process that has since been replaced or closed are ignored.
                if let Some(activity) = self
                    .item_for_session(session)
                    .and_then(|agent| self.activities.get_mut(&agent))
                {
                    activity.apply(&event, sent_at);
                }
            }
            AppEvent::WorktreeReady(agent, result) => self.worktree_ready(agent, result),
            AppEvent::ProjectsListed(refresh, listings) => {
                if refresh == self.projects_refresh {
                    self.replace_project_listings(listings);
                }
            }
            AppEvent::WorktreeRemoved(path, result) => {
                self.removing_worktrees.remove(&path);
                if let Err(error) = result {
                    // Git names the folder by its full path, which can push the
                    // reason off the bar; its name says the same.
                    let name = directory_name(&path);
                    let reason = error.replace(&path.display().to_string(), &name);
                    self.notice = Some(format!("couldn't remove worktree {name}: {reason}"));
                }
                self.refresh_projects();
            }
            AppEvent::CopyToClipboard(session, text) => {
                self.copy_to_clipboard(text, format!("session {session} (OSC 52)"));
            }
            AppEvent::CopyFailed(error) => self.copy_failed(&error),
        }
    }

    /// Frame `frame` was rendered in `rendering` and handed to the frame writer.
    pub fn frame_rendered(&mut self, frame: u64, rendering: Duration) {
        self.latency.frame_rendered(frame, rendering);
    }

    pub fn draw(&mut self, frame: &mut Frame) -> Option<CursorPlacement> {
        let record = ui::draw(self, frame);
        self.click_targets = record.clicks;
        self.pane_regions = record.panes;
        if let Some(cursor) = record.cursor {
            frame.set_cursor_position(cursor.position);
        }
        record.cursor
    }

    /// Stops every child before the app exits, including closed ones still stopping.
    pub fn shutdown(&mut self) {
        let children = self
            .processes
            .values_mut()
            .filter_map(|process| process.pty.take_child())
            .collect();
        stop_children(children);
        self.stopping.retain(|stopping| !stopping.is_finished());
        if !self.stopping.is_empty() {
            log(format!(
                "waiting for closed processes to stop ({})",
                self.stopping.len()
            ));
        }
        for stopping in self.stopping.drain(..) {
            let _ = stopping.join();
        }
    }

    /// Stops a closed or replaced process without holding up the UI.
    fn stop_in_background(&mut self, mut process: Process) {
        self.stopping.retain(|stopping| !stopping.is_finished());
        if let Some(child) = process.pty.take_child() {
            self.stopping.push(stop_in_background(child));
        }
    }

    pub fn worktree_setup(&self, agent: ItemId) -> Option<&WorktreeSetup> {
        self.worktree_setups.get(&agent)
    }

    pub fn process_status(&self, item: ItemId) -> ProcessStatus {
        match self.processes.get(&item) {
            None => ProcessStatus::NotStarted,
            Some(process) => match process.pty.exit {
                Some(code) => ProcessStatus::Exited {
                    code,
                    since: process.exited_at.unwrap_or(process.started_at),
                },
                None => ProcessStatus::Running {
                    since: process.started_at,
                },
            },
        }
    }

    /// Running agents that need the user, longest-waiting first.
    pub fn waiting_agents(&self) -> Vec<ItemId> {
        let mut waiting: Vec<(ItemId, Instant)> = self
            .workspace
            .agents
            .iter()
            .filter(|agent| matches!(self.process_status(agent.id), ProcessStatus::Running { .. }))
            .filter_map(|agent| {
                self.activities
                    .get(&agent.id)
                    .filter(|activity| activity.needs_input())
                    .map(|activity| (agent.id, activity.since))
            })
            .collect();
        waiting.sort_by_key(|(_, since)| *since);
        waiting.into_iter().map(|(agent, _)| agent).collect()
    }

    /// The agent being viewed right now, if any.
    pub fn viewed_agent(&self) -> Option<ItemId> {
        match self.view {
            View::Agent { agent, .. } => Some(agent),
            _ => None,
        }
    }

    /// Another agent that needs the user, for the alert banner (not shown in the overview).
    pub fn alert(&self) -> Option<(ItemId, &AgentActivity)> {
        if self.view == View::Overview {
            return None;
        }
        let viewed = self.viewed_agent();
        self.waiting_agents()
            .into_iter()
            .filter(|agent| Some(*agent) != viewed)
            .filter_map(|agent| {
                self.activities
                    .get(&agent)
                    .map(|activity| (agent, activity))
            })
            .find(|(agent, activity)| self.dismissed_alerts.get(agent) != Some(&activity.since))
    }

    /// The agent or terminal the overview's selection is on (`None` on a project folder).
    pub fn selected_overview_item(&self) -> Option<ItemId> {
        match self.selected_overview_entry()? {
            OverviewEntry::Item(item) => Some(item),
            OverviewEntry::Folder(_) => None,
        }
    }

    pub fn selected_overview_entry(&self) -> Option<OverviewEntry> {
        self.overview_items().get(self.overview_selection).copied()
    }

    /// The PROJECTS rows: each project's main checkout, then its worktrees.
    pub fn project_folders(&self) -> Vec<ProjectFolder> {
        project_folders(&self.project_listings)
    }

    /// The agents, then terminals, working in `folders[index]` (the deepest
    /// project folder holding their cwd).
    pub fn items_in_folder(&self, folders: &[ProjectFolder], index: usize) -> Vec<ItemId> {
        let agents = self
            .workspace
            .agents
            .iter()
            .map(|agent| (agent.id, &agent.cwd));
        let terminals = self
            .workspace
            .terminals
            .iter()
            .map(|terminal| (terminal.id, &terminal.cwd));
        agents
            .chain(terminals)
            .filter(|(_, cwd)| folder_holding(folders, cwd) == Some(index))
            .map(|(item, _)| item)
            .collect()
    }

    /// The item whose pane receives keystrokes.
    pub fn focused_item(&self) -> Option<ItemId> {
        match self.view {
            View::Overview => None,
            View::Terminal { terminal } => Some(terminal),
            View::Agent {
                agent,
                focus: PaneFocus::Shell(terminal),
            } => {
                let still_linked = self
                    .workspace
                    .terminal(terminal)
                    .is_some_and(|shell| shell.linked_agent == Some(agent));
                Some(if still_linked { terminal } else { agent })
            }
            View::Agent {
                agent,
                focus: PaneFocus::Main,
            } => Some(agent),
        }
    }

    /// The shell shown expanded next to `agent`: the last one focused, else the first.
    pub fn expanded_shell_of(&self, agent: ItemId) -> Option<ItemId> {
        let shells = self.workspace.linked_terminals(agent);
        let remembered = self
            .expanded_shells
            .get(&agent)
            .filter(|shell| shells.iter().any(|linked| linked.id == **shell));
        remembered
            .copied()
            .or_else(|| shells.first().map(|shell| shell.id))
    }

    /// Where ⌃⇧T goes next in the agent view: agent → shell 1 → shell 2 → … → agent.
    pub fn next_focus(&self) -> Option<PaneFocus> {
        let View::Agent { agent, focus } = self.view else {
            return None;
        };
        let mut stops = vec![PaneFocus::Main];
        stops.extend(
            self.workspace
                .linked_terminals(agent)
                .iter()
                .map(|shell| PaneFocus::Shell(shell.id)),
        );
        if stops.len() < 2 {
            return None;
        }
        let current = stops.iter().position(|stop| *stop == focus).unwrap_or(0);
        Some(stops[(current + 1) % stops.len()])
    }

    fn overview_items(&self) -> Vec<OverviewEntry> {
        let agents = self
            .workspace
            .agents
            .iter()
            .map(|agent| OverviewEntry::Item(agent.id));
        let folders = (0..self.project_folders().len()).map(OverviewEntry::Folder);
        let terminals = self
            .workspace
            .terminals
            .iter()
            .map(|terminal| OverviewEntry::Item(terminal.id));
        agents.chain(folders).chain(terminals).collect()
    }

    /// Keeps the selection on a row after rows go away.
    fn clamp_overview_selection(&mut self) {
        let item_count = self.overview_items().len();
        self.overview_selection = self.overview_selection.min(item_count.saturating_sub(1));
    }

    /// The agent or terminal whose current process is `session`.
    fn item_for_session(&self, session: SessionId) -> Option<ItemId> {
        self.processes
            .iter()
            .find(|(_, process)| process.pty.id == session)
            .map(|(item, _)| *item)
    }

    fn process_for_session(&mut self, session: SessionId) -> Option<&mut Process> {
        self.processes
            .values_mut()
            .find(|process| process.pty.id == session)
    }

    // ---- input -------------------------------------------------------------

    /// Where the key press or paste went; `None` for other input.
    fn handle_input(&mut self, input: Event) -> Option<Typed> {
        match input {
            Event::Key(key) if key.kind != KeyEventKind::Release => Some(self.handle_key(key)),
            Event::Paste(text) => Some(self.handle_paste(&text)),
            Event::Mouse(mouse) => {
                self.handle_mouse(mouse);
                None
            }
            Event::Resize(columns, lines) => {
                self.screen = Rect::new(0, 0, columns, lines);
                self.cell_pixels = host_cell_pixels().unwrap_or(FALLBACK_CELL_PIXELS);
                self.sync_pane_sizes();
                None
            }
            Event::Key(_) | Event::FocusGained | Event::FocusLost => None,
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> Typed {
        if self.log_keys {
            log(format!(
                "key {:?} modifiers {:?} kind {:?}",
                key.code, key.modifiers, key.kind
            ));
        }
        self.notice = None;
        self.clear_highlight();
        if self.prompt.is_some() {
            self.handle_prompt_key(&key);
            return Typed::Ui;
        }
        if let Some(command) = self.shortcut_command(&key) {
            self.run(command);
            return Typed::Ui;
        }
        match self.view {
            View::Overview => {
                self.handle_overview_key(&key);
                Typed::Ui
            }
            View::Agent { .. } | View::Terminal { .. } => self.handle_pane_key(&key),
        }
    }

    /// App shortcuts work everywhere a prompt isn't open: Ctrl+Shift+letter, plus
    /// plain Ctrl+G for the overview (as the design labels it). Programs inside
    /// therefore never receive Ctrl+G (claude's open-in-editor, nano's help).
    fn shortcut_command(&self, key: &KeyEvent) -> Option<Command> {
        if ctrl_letter(key, false) == Some('g') {
            return Some(Command::ShowOverview);
        }
        let letter = ctrl_letter(key, true)?;
        match letter {
            'g' => Some(Command::ShowOverview),
            'n' => Some(Command::NextWaiting),
            't' => Some(Command::ToggleFocus),
            'b' => Some(Command::NewTerminal),
            'w' => self
                .focused_item()
                .or_else(|| self.selected_overview_item())
                .map(Command::Close),
            _ => None,
        }
    }

    fn handle_overview_key(&mut self, key: &KeyEvent) {
        let item_count = self.overview_items().len();
        match key.code {
            KeyCode::Enter => match self.selected_overview_entry() {
                Some(OverviewEntry::Item(item)) => self.run(Command::Open(item)),
                Some(OverviewEntry::Folder(folder)) => self.run(Command::ReopenFolder(folder)),
                None => {}
            },
            KeyCode::Tab => self.run(Command::NextWaiting),
            KeyCode::Char(digit @ '1'..='3') => self.quick_answer(digit),
            KeyCode::Char('n') => self.run(Command::NewAgent),
            KeyCode::Char('b') => self.run(Command::NewTerminal),
            KeyCode::Char('x') => match self.selected_overview_entry() {
                Some(OverviewEntry::Item(item)) => self.run(Command::Close(item)),
                Some(OverviewEntry::Folder(folder)) => self.run(Command::RemoveWorktree(folder)),
                None => {}
            },
            KeyCode::Char('q') => self.run(Command::Quit),
            KeyCode::Up | KeyCode::Left | KeyCode::Char('k' | 'h') if item_count > 0 => {
                self.overview_selection = (self.overview_selection + item_count - 1) % item_count;
            }
            KeyCode::Down | KeyCode::Right | KeyCode::Char('j' | 'l') if item_count > 0 => {
                self.overview_selection = (self.overview_selection + 1) % item_count;
            }
            _ => {}
        }
    }

    fn handle_pane_key(&mut self, key: &KeyEvent) -> Typed {
        let Some(item) = self.focused_item() else {
            return Typed::Ui;
        };
        if matches!(self.process_status(item), ProcessStatus::Exited { .. }) {
            if key.code == KeyCode::Enter {
                self.run(Command::Restart(item));
            }
            return Typed::Ui;
        }
        let Some(process) = self.processes.get(&item) else {
            return Typed::Ui;
        };
        match encode_key(key, process.pty.mode()) {
            Some(bytes) => {
                process.pty.send_typed(bytes);
                Typed::Program(process.pty.id)
            }
            None => Typed::Ui,
        }
    }

    fn handle_paste(&mut self, text: &str) -> Typed {
        self.clear_highlight();
        if let Some(prompt) = &mut self.prompt {
            prompt.paste(text);
            return Typed::Ui;
        }
        let Some(process) = self
            .focused_item()
            .and_then(|item| self.processes.get(&item))
        else {
            return Typed::Ui;
        };
        process
            .pty
            .send_typed(encode_paste(text, process.pty.mode()));
        // An ended program gets nothing, so nothing will answer.
        if process.pty.is_running() {
            Typed::Program(process.pty.id)
        } else {
            Typed::Ui
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        if self.log_keys {
            log(format!(
                "mouse {:?} at {},{} modifiers {:?}",
                mouse.kind, mouse.column, mouse.row, mouse.modifiers
            ));
        }
        let position = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(button) => self.mouse_down(button, position, mouse.modifiers),
            MouseEventKind::Drag(button) => self.mouse_drag(button, position, mouse.modifiers),
            MouseEventKind::Up(button) => self.mouse_up(button, position, mouse.modifiers),
            MouseEventKind::ScrollUp => {
                self.scroll_pane_at(position, WheelDirection::Up, mouse.modifiers)
            }
            MouseEventKind::ScrollDown => {
                self.scroll_pane_at(position, WheelDirection::Down, mouse.modifiers)
            }
            _ => {}
        }
    }

    /// A left press on a button runs it. A press in a pane focuses it, then
    /// grabs the mouse for that pane until the release: the program gets it if
    /// it asked for the mouse, otherwise a left press starts dispatcher's selection.
    fn mouse_down(&mut self, button: MouseButton, position: Position, modifiers: KeyModifiers) {
        self.clear_highlight();
        self.mouse_grab = None;
        if button == MouseButton::Left {
            // Later targets are drawn on top of earlier ones (a button inside a pane).
            let target = self
                .click_targets
                .iter()
                .rev()
                .find(|target| target.area.contains(position));
            if let Some(target) = target.copied() {
                self.notice = None;
                self.run(target.command);
                // A pane's own target only focuses it. As in tmux, the press
                // then goes on to the pane; any other button ends here.
                if !matches!(target.command, Command::Focus(_)) {
                    return;
                }
            }
        }
        let Some(region) = self.pane_at(position) else {
            return;
        };
        let Some(process) = self.processes.get(&region.item) else {
            return;
        };
        let cell = region.cell_at(position);
        let grabbed_by = if mouse_goes_to_program(process) {
            report_to_program(process, button, ReportAction::Press, cell, modifiers);
            GrabbedBy::Program
        } else if button == MouseButton::Left {
            let kind = self.clicks.press(position, Instant::now());
            let mut screen = process.pty.lock_screen();
            let point = grid_point(&*screen, cell);
            start_selection(&mut *screen, point, kind);
            self.highlighted = Some(region.item);
            GrabbedBy::Selection
        } else {
            return;
        };
        if self.log_keys {
            log(format!(
                "the press in {:?} goes to {grabbed_by:?}",
                region.item
            ));
        }
        self.mouse_grab = Some(MouseGrab {
            item: region.item,
            grabbed_by,
            last_cell: cell,
        });
    }

    /// A drag goes to the grabbed pane, along its edge once the pointer leaves it.
    fn mouse_drag(&mut self, button: MouseButton, position: Position, modifiers: KeyModifiers) {
        let Some(mut grab) = self.mouse_grab else {
            return;
        };
        grab.last_cell = self.grabbed_cell(&grab, position);
        self.mouse_grab = Some(grab);
        let Some(process) = self.processes.get(&grab.item) else {
            return;
        };
        match grab.grabbed_by {
            GrabbedBy::Program => {
                // A program that asked only for clicks (mode 1000) gets the press and the release.
                if process
                    .pty
                    .mode()
                    .intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
                {
                    report_to_program(
                        process,
                        button,
                        ReportAction::Drag,
                        grab.last_cell,
                        modifiers,
                    );
                }
            }
            GrabbedBy::Selection => {
                let mut screen = process.pty.lock_screen();
                let point = grid_point(&*screen, grab.last_cell);
                extend_selection(&mut *screen, point);
            }
        }
    }

    /// The release goes to the grabbed pane. Dispatcher's selection goes to the
    /// clipboard, stays highlighted, and ends the grab.
    fn mouse_up(&mut self, button: MouseButton, position: Position, modifiers: KeyModifiers) {
        let Some(grab) = self.mouse_grab else {
            return;
        };
        let cell = self.grabbed_cell(&grab, position);
        let Some(process) = self.processes.get(&grab.item) else {
            return;
        };
        match grab.grabbed_by {
            // A program's grab outlives the release: with two buttons down, the
            // other release must reach it too. The next press replaces the grab.
            GrabbedBy::Program => {
                report_to_program(process, button, ReportAction::Release, cell, modifiers)
            }
            GrabbedBy::Selection => {
                let text = process.pty.lock_screen().selection_to_string();
                self.mouse_grab = None;
                if let Some(text) = text.filter(|text| !text.is_empty()) {
                    self.copy_to_clipboard(text, "a selection".into());
                }
            }
        }
    }

    /// The grabbed pane's cell under `position`. While the pane isn't drawn (the
    /// view changed with the button down), the last cell the mouse reached.
    fn grabbed_cell(&self, grab: &MouseGrab, position: Position) -> Position {
        self.pane_region(grab.item)
            .map_or(grab.last_cell, |region| region.cell_at(position))
    }

    /// Removes dispatcher's highlight; what it copied stays on the clipboard.
    fn clear_highlight(&mut self) {
        if let Some(item) = self.highlighted.take()
            && let Some(process) = self.processes.get(&item)
        {
            process.pty.lock_screen().selection = None;
        }
    }

    /// `source` says what copied the text, for the log.
    fn copy_to_clipboard(&mut self, text: String, source: String) {
        if let Err(error) = self.clipboard.copy(text, source) {
            self.copy_failed(&format!("{error:#}"));
        }
    }

    fn copy_failed(&mut self, error: &str) {
        log(format!("couldn't copy: {error}"));
        self.notice = Some(format!("couldn't copy: {error}"));
    }

    /// The pane drawn at `position`.
    fn pane_at(&self, position: Position) -> Option<PaneRegion> {
        self.pane_regions
            .iter()
            .find(|region| region.area.contains(position))
            .copied()
    }

    /// Where `item`'s pane is drawn.
    fn pane_region(&self, item: ItemId) -> Option<PaneRegion> {
        self.pane_regions
            .iter()
            .find(|region| region.item == item)
            .copied()
    }

    fn scroll_pane_at(
        &mut self,
        position: Position,
        direction: WheelDirection,
        modifiers: KeyModifiers,
    ) {
        let Some(region) = self.pane_at(position) else {
            return;
        };
        let Some(process) = self.processes.get(&region.item) else {
            return;
        };
        let mode = process.pty.mode();
        match wheel_action(mode) {
            WheelAction::ReportToProgram => {
                // One report per tick, exactly what the program would get from iTerm2; it scrolls itself.
                let cell = region.cell_at(position);
                if let Some(report) =
                    encode_wheel_report(direction, cell.x, cell.y, modifiers, mode)
                {
                    process.pty.write(report);
                }
            }
            WheelAction::ArrowKeys => {
                let arrow = match direction {
                    WheelDirection::Up => KeyCode::Up,
                    WheelDirection::Down => KeyCode::Down,
                };
                let bytes =
                    encode_key(&KeyEvent::new(arrow, KeyModifiers::NONE), mode).unwrap_or_default();
                process
                    .pty
                    .write(bytes.repeat(SCROLL_LINES_PER_WHEEL_TICK as usize));
            }
            WheelAction::ScrollBack => {
                let lines = match direction {
                    WheelDirection::Up => SCROLL_LINES_PER_WHEEL_TICK,
                    WheelDirection::Down => -SCROLL_LINES_PER_WHEEL_TICK,
                };
                process.pty.scroll_view(Scroll::Delta(lines));
            }
        }
    }

    // ---- commands ------------------------------------------------------------

    fn run(&mut self, command: Command) {
        match command {
            Command::ShowOverview => {
                if let Some(item) = self.viewed_agent().or(self.focused_item()) {
                    self.select_in_overview(item);
                }
                self.view = View::Overview;
            }
            Command::Open(item) => self.open(item),
            Command::NextWaiting => self.open_next_waiting(),
            Command::DismissAlert(agent) => {
                if let Some(activity) = self.activities.get(&agent) {
                    self.dismissed_alerts.insert(agent, activity.since);
                }
            }
            Command::ToggleFocus => {
                if let Some(focus) = self.next_focus() {
                    self.run(Command::Focus(focus));
                }
            }
            Command::Focus(focus) => {
                if let View::Agent { agent, .. } = self.view {
                    self.focus_in_agent_view(agent, focus);
                }
            }
            Command::NewAgent => self.open_new_agent_prompt(),
            Command::NewTerminal => self.open_new_terminal_prompt(),
            Command::LinkTerminal(agent) => self.open_link_prompt(agent),
            Command::Unlink(terminal) => {
                self.workspace.unlink(terminal);
                self.unfocus_shell(terminal);
                self.sync_pane_sizes();
            }
            Command::Restart(item) => {
                if let Err(error) = self.start_process(item) {
                    self.notice = Some(format!("couldn't restart: {error:#}"));
                }
            }
            Command::Close(item) => self.request_close(item),
            Command::ReopenFolder(folder) => self.reopen_folder(folder),
            Command::RemoveWorktree(folder) => self.request_remove_worktree(folder),
            Command::Quit => self.request_quit(),
        }
    }

    fn open(&mut self, item: ItemId) {
        match self.workspace.kind_of(item) {
            Some(ItemKind::Agent) => {
                self.view = View::Agent {
                    agent: item,
                    focus: PaneFocus::Main,
                }
            }
            Some(ItemKind::Terminal) => match self
                .workspace
                .terminal(item)
                .and_then(|terminal| terminal.linked_agent)
            {
                Some(agent) => self.focus_in_agent_view(agent, PaneFocus::Shell(item)),
                None => self.view = View::Terminal { terminal: item },
            },
            None => {}
        }
    }

    /// Shows `agent` with `focus`; a focused shell also becomes the expanded one.
    fn focus_in_agent_view(&mut self, agent: ItemId, focus: PaneFocus) {
        if let PaneFocus::Shell(shell) = focus {
            let collapsing = self
                .expanded_shell_of(agent)
                .filter(|expanded| *expanded != shell);
            // A collapsed shell shows its newest lines, so it leaves its history behind.
            if let Some(process) = collapsing.and_then(|expanded| self.processes.get(&expanded)) {
                process.pty.scroll_view(Scroll::Bottom);
            }
            self.expanded_shells.insert(agent, shell);
        }
        self.view = View::Agent { agent, focus };
    }

    /// If `terminal` had focus in the agent view, focus goes back to the agent.
    fn unfocus_shell(&mut self, terminal: ItemId) {
        if let View::Agent {
            agent,
            focus: PaneFocus::Shell(focused),
        } = self.view
            && focused == terminal
        {
            self.view = View::Agent {
                agent,
                focus: PaneFocus::Main,
            };
        }
    }

    fn open_next_waiting(&mut self) {
        let viewed = self.viewed_agent();
        match self
            .waiting_agents()
            .into_iter()
            .find(|agent| Some(*agent) != viewed)
        {
            Some(agent) => {
                self.select_in_overview(agent);
                self.open(agent);
            }
            None => self.notice = Some("no other agent is waiting on you".into()),
        }
    }

    /// Answers the selected agent's permission prompt from the overview by
    /// sending the digit, exactly as if it was typed in its pane.
    fn quick_answer(&mut self, digit: char) {
        let Some(agent) = self
            .selected_overview_item()
            .filter(|item| self.workspace.agent(*item).is_some())
        else {
            self.notice = Some("select an agent to answer".into());
            return;
        };
        let waiting = self
            .activities
            .get(&agent)
            .is_some_and(AgentActivity::needs_input);
        let Some(process) = self
            .processes
            .get(&agent)
            .filter(|process| waiting && process.pty.is_running())
        else {
            let name = self
                .workspace
                .agent(agent)
                .map(|agent| agent.name.clone())
                .unwrap_or_default();
            self.notice = Some(format!("{name} isn't waiting on you"));
            return;
        };
        if let Some(bytes) = encode_key(
            &KeyEvent::new(KeyCode::Char(digit), KeyModifiers::NONE),
            process.pty.mode(),
        ) {
            process.pty.write(bytes);
        }
    }

    fn select_in_overview(&mut self, item: ItemId) {
        self.select_overview_entry(OverviewEntry::Item(item));
    }

    fn select_overview_entry(&mut self, entry: OverviewEntry) {
        if let Some(index) = self.overview_items().iter().position(|row| *row == entry) {
            self.overview_selection = index;
        }
    }

    /// The agent new things default to: the one being viewed, or the one selected in the overview.
    fn current_agent(&self) -> Option<ItemId> {
        match self.view {
            View::Agent { agent, .. } => Some(agent),
            View::Terminal { .. } => None,
            View::Overview => self
                .selected_overview_item()
                .filter(|item| self.workspace.agent(*item).is_some()),
        }
    }

    /// Where a new terminal starts: the folder of the terminal or agent in view
    /// (or selected in the overview), else the folder dispatcher was launched in.
    fn default_directory(&self) -> String {
        let directory = match self.view {
            View::Terminal { terminal } => self
                .workspace
                .terminal(terminal)
                .map(|terminal| terminal.cwd.clone()),
            _ => self
                .current_agent()
                .and_then(|agent| self.workspace.agent(agent))
                .map(|agent| agent.cwd.clone()),
        };
        display_path(directory.as_deref().unwrap_or(&self.launch_dir))
    }

    fn open_new_agent_prompt(&mut self) {
        // Always the launch folder, not the current agent's: that is often its
        // worktree, and new agents belong in the main checkout.
        let form = NewAgentForm::new(&display_path(&self.launch_dir), &self.launch_dir);
        self.prompt = Some(Prompt::new(PromptKind::NewAgent(form)));
    }

    fn open_new_terminal_prompt(&mut self) {
        let mut link_choices: Vec<LinkChoice> = self
            .workspace
            .agents
            .iter()
            .map(|agent| LinkChoice {
                agent: Some(agent.id),
                label: agent.name.clone(),
            })
            .collect();
        link_choices.push(LinkChoice {
            agent: None,
            label: "none".into(),
        });
        let current = self.current_agent();
        let link_index = link_choices
            .iter()
            .position(|choice| choice.agent == current)
            .unwrap_or(link_choices.len() - 1);
        let form = NewTerminalForm {
            command: TextField::default(),
            directory: TextField::with_text(&self.default_directory()),
            link_choices,
            link_index,
            focus: TerminalField::Command,
        };
        self.prompt = Some(Prompt::new(PromptKind::NewTerminal(form)));
    }

    fn open_link_prompt(&mut self, agent: ItemId) {
        let Some(agent_name) = self.workspace.agent(agent).map(|agent| agent.name.clone()) else {
            return;
        };
        let choices: Vec<(ItemId, String)> = self
            .workspace
            .terminals
            .iter()
            .filter(|terminal| terminal.linked_agent != Some(agent))
            .map(|terminal| {
                let linked_to = terminal
                    .linked_agent
                    .and_then(|other| self.workspace.agent(other))
                    .map(|other| other.name.as_str());
                let label = match linked_to {
                    Some(other) => format!("{} (now ↳ {other})", terminal.name),
                    None => terminal.name.clone(),
                };
                (terminal.id, label)
            })
            .collect();
        if choices.is_empty() {
            self.notice = Some("no other terminals to link: press ⌃⇧B to start one".into());
            return;
        }
        let form = LinkTerminalForm {
            agent,
            agent_name,
            choices,
            index: 0,
        };
        self.prompt = Some(Prompt::new(PromptKind::LinkTerminal(form)));
    }

    fn request_close(&mut self, item: ItemId) {
        let still_running = matches!(self.process_status(item), ProcessStatus::Running { .. });
        let confirmation = match self.workspace.kind_of(item) {
            Some(ItemKind::Agent) => {
                let name = self
                    .workspace
                    .agent(item)
                    .map(|agent| agent.name.clone())
                    .unwrap_or_default();
                Confirmation {
                    question: format!("close agent {name}? claude will stop"),
                    confirm_label: "close".into(),
                    action: ConfirmAction::CloseAgent(item),
                }
            }
            Some(ItemKind::Terminal) => {
                let name = self
                    .workspace
                    .terminal(item)
                    .map(|terminal| terminal.name.clone())
                    .unwrap_or_default();
                Confirmation {
                    question: format!("close terminal {name}? its process will stop"),
                    confirm_label: "close".into(),
                    action: ConfirmAction::CloseTerminal(item),
                }
            }
            None => return,
        };
        if still_running {
            self.prompt = Some(Prompt::new(PromptKind::Confirm(confirmation)));
        } else {
            self.confirm(confirmation.action.clone());
        }
    }

    /// Shows the agent already working in the project folder, or starts a fresh
    /// claude there, named after its branch (the folder's name for a main checkout).
    fn reopen_folder(&mut self, index: usize) {
        let folders = self.project_folders();
        let Some(folder) = folders.get(index) else {
            return;
        };
        if self.refuse_while_removing(folder) {
            return;
        }
        let working_there = self
            .items_in_folder(&folders, index)
            .into_iter()
            .find(|item| self.workspace.agent(*item).is_some());
        if let Some(agent) = working_there {
            self.open(agent);
            return;
        }
        let name = match (&folder.branch, folder.is_root) {
            (Some(branch), false) => branch.clone(),
            _ => directory_name(&folder.path),
        };
        match self.start_agent(&name, &folder.path) {
            Ok(agent) => {
                self.select_in_overview(agent);
                self.open(agent);
            }
            Err(error) => self.notice = Some(format!("couldn't start claude: {error:#}")),
        }
    }

    /// Asks before deleting a project worktree's folder. Refused for a main
    /// checkout, and while an agent or terminal works in the folder.
    fn request_remove_worktree(&mut self, index: usize) {
        let folders = self.project_folders();
        let Some(folder) = folders.get(index) else {
            return;
        };
        if folder.is_root {
            self.notice = Some("a project's main checkout can't be removed".into());
            return;
        }
        if self.refuse_while_removing(folder) {
            return;
        }
        if let Some(name) = self
            .items_in_folder(&folders, index)
            .first()
            .and_then(|item| self.workspace.name_of(*item))
        {
            self.notice = Some(format!("close {name} first: it's working in this worktree"));
            return;
        }
        let branch = folder.branch.clone().unwrap_or_default();
        let confirmation = Confirmation {
            question: format!(
                "remove worktree {branch}? its folder is deleted; branch {branch} stays"
            ),
            confirm_label: "remove".into(),
            action: ConfirmAction::RemoveWorktree {
                main: folder.main.clone(),
                path: folder.path.clone(),
            },
        };
        self.prompt = Some(Prompt::new(PromptKind::Confirm(confirmation)));
    }

    pub fn is_being_removed(&self, folder: &ProjectFolder) -> bool {
        self.removing_worktrees.contains(&folder.path)
    }

    /// Says so, and returns true, when git is still deleting `folder`.
    fn refuse_while_removing(&mut self, folder: &ProjectFolder) -> bool {
        if !self.is_being_removed(folder) {
            return false;
        }
        let name = folder.branch.as_deref().unwrap_or("this worktree");
        self.notice = Some(format!("worktree {name} is still being removed"));
        true
    }

    /// Replaces the project rows, keeping the overview's selection on the same
    /// agent, terminal or folder: folder rows can come and go, which moves every
    /// row after them. A selected worktree that's gone hands the selection to its
    /// project's main checkout, never to whatever row moved up into its place.
    fn replace_project_listings(&mut self, listings: Vec<ProjectListing>) {
        let selected_item = self.selected_overview_item();
        let selected_folder = match self.selected_overview_entry() {
            Some(OverviewEntry::Folder(index)) => self
                .project_folders()
                .get(index)
                .map(|folder| (folder.path.clone(), folder.main.clone())),
            _ => None,
        };
        self.project_listings = listings;
        // Folder click targets name rows by position, which just changed; until
        // the next frame redraws them, a click on a folder row does nothing.
        self.click_targets.retain(|target| {
            !matches!(
                target.command,
                Command::ReopenFolder(_) | Command::RemoveWorktree(_)
            )
        });
        if let Some(item) = selected_item {
            self.select_in_overview(item);
        } else if let Some((path, main)) = selected_folder {
            let folders = self.project_folders();
            let index = folders
                .iter()
                .position(|folder| folder.path == path)
                .or_else(|| folders.iter().position(|folder| folder.path == main));
            if let Some(index) = index {
                self.select_overview_entry(OverviewEntry::Folder(index));
            }
        }
        self.clamp_overview_selection();
    }

    /// Lists every project's worktrees on a thread; `AppEvent::ProjectsListed`
    /// brings them back, so the UI never waits on git.
    fn refresh_projects(&mut self) {
        let roots = self.projects.roots().to_vec();
        if roots.is_empty() {
            return;
        }
        self.projects_refresh += 1;
        let refresh = self.projects_refresh;
        let app_events = self.app_events.clone();
        let started = std::thread::Builder::new()
            .name("list projects".into())
            .spawn(move || {
                let started = Instant::now();
                let listings = list_projects(&roots);
                log(format!(
                    "listed {} projects in {} ms",
                    listings.len(),
                    started.elapsed().as_millis()
                ));
                let _ = app_events.send(AppEvent::ProjectsListed(refresh, listings));
            });
        if let Err(error) = started {
            self.notice = Some(format!("couldn't list the projects' worktrees: {error}"));
        }
    }

    /// Remembers the repo whose main checkout is `main` as a project.
    fn record_project(&mut self, main: &Path) {
        match self.projects.add(main) {
            Ok(false) => {}
            Ok(true) => {
                let mut listings = self.project_listings.clone();
                listings.push(ProjectListing::unlisted(main));
                self.replace_project_listings(listings);
                self.refresh_projects();
            }
            Err(error) => self.notice = Some(format!("couldn't save the project: {error:#}")),
        }
    }

    fn request_quit(&mut self) {
        let running = self
            .processes
            .values()
            .filter(|process| process.pty.is_running())
            .count();
        if running == 0 {
            self.should_quit = true;
            return;
        }
        let noun = if running == 1 { "process" } else { "processes" };
        let confirmation = Confirmation {
            question: format!("quit dispatcher? {running} running {noun} will stop"),
            confirm_label: "quit".into(),
            action: ConfirmAction::Quit,
        };
        self.prompt = Some(Prompt::new(PromptKind::Confirm(confirmation)));
    }

    // ---- prompt --------------------------------------------------------------

    fn handle_prompt_key(&mut self, key: &KeyEvent) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        match prompt.handle_key(key) {
            PromptOutcome::Editing => {}
            PromptOutcome::Cancelled => self.prompt = None,
            PromptOutcome::Submitted => self.submit_prompt(),
        }
    }

    fn submit_prompt(&mut self) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        let result = match &prompt.kind {
            PromptKind::NewAgent(form) => self.create_agent(form),
            PromptKind::NewTerminal(form) => self.create_terminal(form),
            PromptKind::LinkTerminal(form) => {
                if let Some((terminal, _)) = form.choices.get(form.index) {
                    self.workspace.link(*terminal, form.agent);
                    self.sync_pane_sizes();
                    self.focus_in_agent_view(form.agent, PaneFocus::Shell(*terminal));
                }
                Ok(())
            }
            PromptKind::Confirm(confirmation) => {
                self.confirm(confirmation.action.clone());
                Ok(())
            }
        };
        if let Err(error) = result {
            // Keep the prompt open with what was typed, and say what went wrong.
            self.prompt = Some(Prompt {
                error: Some(format!("{error:#}")),
                ..prompt
            });
        }
    }

    /// The name a new agent in `cwd` gets when its name field is left empty: the
    /// folder's name, made unique.
    pub fn default_agent_name(&self, cwd: &Path) -> String {
        self.workspace.unique_agent_name(&directory_name(cwd))
    }

    fn create_agent(&mut self, form: &NewAgentForm) -> Result<()> {
        let NewAgentStep::Name { cwd, .. } = &form.step else {
            bail!("pick the agent's folder first");
        };
        let typed_name = form.name.text().trim();
        let name = if typed_name.is_empty() {
            directory_name(cwd)
        } else {
            typed_name.to_string()
        };
        let agent = match form.name_effect() {
            NameEffect::Label | NameEffect::NotARepo => self.start_agent(&name, cwd)?,
            NameEffect::ExistingWorktree { repo, worktree } => {
                self.start_agent(&name, &repo.agent_cwd(worktree))?
            }
            NameEffect::NewWorktree { repo, branch } => {
                self.add_agent_in_new_worktree(&name, cwd, repo, branch)?
            }
        };
        self.view = View::Agent {
            agent,
            focus: PaneFocus::Main,
        };
        if let NewAgentStep::Name {
            repo: Some(repo), ..
        } = &form.step
            && let Some(main) = &repo.main
        {
            self.record_project(main);
        }
        Ok(())
    }

    /// Adds an agent and starts claude in `cwd`.
    fn start_agent(&mut self, name: &str, cwd: &Path) -> Result<ItemId> {
        let agent = self.workspace.add_agent(name, cwd);
        if let Err(error) = self.start_process(agent) {
            self.workspace.remove_agent(agent);
            return Err(error);
        }
        Ok(agent)
    }

    /// Adds an agent at once, and creates its worktree in the background; claude
    /// starts when `AppEvent::WorktreeReady` arrives. Until then the agent is in
    /// the folder the user picked.
    fn add_agent_in_new_worktree(
        &mut self,
        name: &str,
        cwd: &Path,
        repo: &RepoWorktrees,
        branch: &str,
    ) -> Result<ItemId> {
        // Checked here, so a name that can't work keeps the prompt open with the
        // reason instead of adding an agent that fails after the fetch.
        let main = repo.main_checkout()?.to_path_buf();
        let already_creating = self.worktree_setups.values().any(|setup| {
            matches!(setup, WorktreeSetup::Creating { branch: pending, main: pending_main }
                if pending == branch && *pending_main == main)
        });
        if already_creating {
            bail!("a worktree for branch '{branch}' is still being created");
        }
        check_new_branch(repo, branch)?;
        let agent = self.workspace.add_agent(name, cwd);
        let app_events = self.app_events.clone();
        let started =
            create_worktree_in_background(repo.clone(), branch.to_string(), move |result| {
                let _ = app_events.send(AppEvent::WorktreeReady(agent, result));
            });
        if let Err(error) = started {
            self.workspace.remove_agent(agent);
            return Err(error);
        }
        self.worktree_setups.insert(
            agent,
            WorktreeSetup::Creating {
                branch: branch.to_string(),
                main,
            },
        );
        Ok(agent)
    }

    fn worktree_ready(&mut self, agent: ItemId, result: Result<PathBuf, String>) {
        if self.workspace.agent(agent).is_none() {
            log(format!(
                "agent {agent} was closed while its worktree was created; nothing started"
            ));
            return;
        }
        match result {
            Ok(cwd) => {
                self.worktree_setups.remove(&agent);
                self.workspace.set_agent_cwd(agent, &cwd);
                self.refresh_projects();
                if let Err(error) = self.start_process(agent) {
                    self.notice = Some(format!("couldn't start claude: {error:#}"));
                }
            }
            Err(error) => {
                self.worktree_setups
                    .insert(agent, WorktreeSetup::Failed(error));
            }
        }
    }

    fn create_terminal(&mut self, form: &NewTerminalForm) -> Result<()> {
        let cwd = resolve_directory(form.directory.text(), &self.launch_dir)?;
        let command =
            Some(form.command.text().trim().to_string()).filter(|command| !command.is_empty());
        let terminal = self
            .workspace
            .add_terminal(&cwd, command, form.linked_agent());
        // Linking shrinks the agent's pane.
        self.sync_pane_sizes();
        if let Err(error) = self.start_process(terminal) {
            self.workspace.remove_terminal(terminal);
            self.sync_pane_sizes();
            return Err(error);
        }
        self.open(terminal);
        Ok(())
    }

    fn confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::CloseAgent(agent) => {
                if let Some(process) = self.processes.remove(&agent) {
                    self.stop_in_background(process);
                }
                self.activities.remove(&agent);
                self.dismissed_alerts.remove(&agent);
                self.worktree_setups.remove(&agent);
                self.workspace.remove_agent(agent);
                if matches!(self.view, View::Agent { agent: shown, .. } if shown == agent) {
                    self.view = View::Overview;
                }
            }
            ConfirmAction::CloseTerminal(terminal) => {
                if let Some(process) = self.processes.remove(&terminal) {
                    self.stop_in_background(process);
                }
                self.workspace.remove_terminal(terminal);
                self.unfocus_shell(terminal);
                if self.view == (View::Terminal { terminal }) {
                    self.view = View::Overview;
                }
            }
            ConfirmAction::RemoveWorktree { main, path } => {
                let app_events = self.app_events.clone();
                let removed_path = path.clone();
                self.removing_worktrees.insert(path.clone());
                let started = remove_worktree_in_background(main, path.clone(), move |result| {
                    let _ = app_events.send(AppEvent::WorktreeRemoved(removed_path, result));
                });
                if let Err(error) = started {
                    self.removing_worktrees.remove(&path);
                    self.notice = Some(format!("{error:#}"));
                }
            }
            ConfirmAction::Quit => self.should_quit = true,
        }
        self.clamp_overview_selection();
        self.sync_pane_sizes();
    }

    // ---- processes -------------------------------------------------------------

    /// Starts (or restarts) the process behind an agent or terminal.
    fn start_process(&mut self, item: ItemId) -> Result<()> {
        let session = self.next_session_id + 1;
        let spec = self.spawn_spec_for(item, session)?;
        let size = self.pane_size_for(item);
        log(format!("starting session {session}: {}", spec.describe()));
        let pty = PtySession::spawn(session, &spec, size, self.app_events.clone())?;
        self.next_session_id = session;
        let replaced = self.processes.insert(
            item,
            Process {
                pty,
                started_at: Instant::now(),
                exited_at: None,
            },
        );
        if let Some(process) = replaced {
            self.stop_in_background(process);
        }
        if self.workspace.agent(item).is_some() {
            self.activities.insert(item, AgentActivity::starting());
        }
        Ok(())
    }

    fn spawn_spec_for(&self, item: ItemId, session: SessionId) -> Result<SpawnSpec> {
        if let Some(agent) = self.workspace.agent(item) {
            let args = vec![
                "--name".into(),
                agent.name.clone(),
                "--settings".into(),
                self.claude_launch.settings_json.clone(),
            ];
            let hook_env = HashMap::from([
                (
                    SOCKET_VAR.to_string(),
                    self.claude_launch.socket_path.display().to_string(),
                ),
                (SESSION_VAR.to_string(), session.to_string()),
            ]);
            return Ok(claude_spec(&agent.cwd, args, hook_env));
        }
        let terminal = self
            .workspace
            .terminal(item)
            .ok_or_else(|| anyhow::anyhow!("item {item} no longer exists"))?;
        shell_spec(&terminal.cwd, terminal.command.as_deref())
    }

    /// The size of the pane that shows `item`, whether or not it's visible right now,
    /// so switching views never makes a program reflow.
    fn pane_size_for(&self, item: ItemId) -> PaneSize {
        let body = screen_areas(self.screen).body;
        let linked_agent = self
            .workspace
            .terminal(item)
            .and_then(|terminal| terminal.linked_agent);
        let size_of = |pane: Rect| (pane.width, pane.height);
        let (columns, lines) = match (self.workspace.kind_of(item), linked_agent) {
            (Some(ItemKind::Agent), _) => {
                size_of(pane_areas(body, !self.workspace.linked_terminals(item).is_empty()).main)
            }
            // Every shell of an agent is sized as the expanded one, so focus changes never resize.
            (Some(ItemKind::Terminal), Some(agent)) => {
                let shells = self.workspace.linked_terminals(agent).len();
                pane_areas(body, true)
                    .side
                    .map_or(size_of(body), |side| shell_pane_size(side.column, shells))
            }
            _ => size_of(pane_areas(body, false).main),
        };
        let (cell_width, cell_height) = self.cell_pixels;
        PaneSize {
            columns: columns.max(1),
            lines: lines.max(1),
            cell_width,
            cell_height,
        }
    }

    fn sync_pane_sizes(&mut self) {
        let sizes: Vec<(ItemId, PaneSize)> = self
            .processes
            .keys()
            .map(|item| (*item, self.pane_size_for(*item)))
            .collect();
        for (item, size) in sizes {
            if let Some(process) = self.processes.get_mut(&item) {
                process.pty.resize(size);
            }
        }
    }
}

/// The letter of Ctrl+letter (`with_shift` false) or Ctrl+Shift+letter (true).
/// The two are only distinguishable when the host terminal speaks the kitty
/// keyboard protocol.
fn ctrl_letter(key: &KeyEvent, with_shift: bool) -> Option<char> {
    let modifiers = key.modifiers
        & (KeyModifiers::CONTROL | KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::SUPER);
    let wanted = if with_shift {
        KeyModifiers::CONTROL | KeyModifiers::SHIFT
    } else {
        KeyModifiers::CONTROL
    };
    if modifiers != wanted {
        return None;
    }
    match key.code {
        KeyCode::Char(c) if c.is_ascii_alphabetic() => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

/// Which pane gets the mouse from a press until its release. As in tmux, the
/// drag and the release go there even after the pointer leaves it.
#[derive(Clone, Copy, Debug)]
struct MouseGrab {
    item: ItemId,
    grabbed_by: GrabbedBy,
    /// The last cell the mouse reached in the pane, for a release that comes
    /// after the pane left the screen.
    last_cell: Position,
}

#[derive(Clone, Copy, Debug)]
enum GrabbedBy {
    /// The program asked for the mouse and does its own selecting and copying
    /// (claude's fullscreen view, vim with mouse=a).
    Program,
    /// Dispatcher selects the text (in the pane's terminal) and copies it on release.
    Selection,
}

/// The program turned on mouse reporting (claude's fullscreen view, vim with
/// mouse=a, htop). As in tmux, it then gets the mouse: clicks, drags and the wheel.
fn program_wants_the_mouse(mode: TermMode) -> bool {
    mode.intersects(TermMode::MOUSE_MODE)
}

/// The program gets the mouse while it runs with mouse reporting on. A program
/// that crashed with reporting on can't answer, so dispatcher selects its last
/// screen instead, and the error can be copied.
fn mouse_goes_to_program(process: &Process) -> bool {
    process.pty.is_running() && program_wants_the_mouse(process.pty.mode())
}

fn report_button(button: MouseButton) -> ReportButton {
    match button {
        MouseButton::Left => ReportButton::Left,
        MouseButton::Middle => ReportButton::Middle,
        MouseButton::Right => ReportButton::Right,
    }
}

/// Sends a mouse report to the program, at `cell` within its pane.
fn report_to_program(
    process: &Process,
    button: MouseButton,
    action: ReportAction,
    cell: Position,
    modifiers: KeyModifiers,
) {
    let mode = process.pty.mode();
    let button = report_button(button);
    if let Some(report) = encode_mouse_report(button, action, cell.x, cell.y, modifiers, mode) {
        process.pty.write(report);
    }
}

/// What the mouse wheel does over a pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WheelAction {
    /// The program asked for the mouse (claude's fullscreen view, vim with mouse=a, htop): it scrolls itself.
    ReportToProgram,
    /// A full-screen program without the mouse (less, man): arrow keys.
    ArrowKeys,
    /// Plain output (a shell): scroll dispatcher's own history of the pane.
    ScrollBack,
}

/// Decided by the modes the program turned on, in the order iTerm2 and alacritty use.
/// The mouse comes first: claude's fullscreen view is on the alternate screen too.
fn wheel_action(mode: TermMode) -> WheelAction {
    if program_wants_the_mouse(mode) {
        WheelAction::ReportToProgram
    } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        WheelAction::ArrowKeys
    } else {
        WheelAction::ScrollBack
    }
}

fn host_cell_pixels() -> Option<(u16, u16)> {
    let size = crossterm::terminal::window_size().ok()?;
    if size.width == 0 || size.height == 0 || size.columns == 0 || size.rows == 0 {
        return None;
    }
    Some((size.width / size.columns, size.height / size.rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ctrl_shift_letters_are_app_shortcuts() {
        let ctrl_shift = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
        assert_eq!(
            ctrl_letter(&KeyEvent::new(KeyCode::Char('G'), ctrl_shift), true),
            Some('g')
        );
        assert_eq!(
            ctrl_letter(&KeyEvent::new(KeyCode::Char('w'), ctrl_shift), true),
            Some('w')
        );
        assert_eq!(
            ctrl_letter(
                &KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
                true
            ),
            None
        );
        assert_eq!(
            ctrl_letter(
                &KeyEvent::new(KeyCode::Char('w'), ctrl_shift | KeyModifiers::ALT),
                true
            ),
            None
        );
        assert_eq!(
            ctrl_letter(&KeyEvent::new(KeyCode::Enter, ctrl_shift), true),
            None
        );
    }

    fn app_without_processes() -> App {
        let (app_events, _events) = std::sync::mpsc::channel();
        let host = HostTerminalInfo {
            foreground: alacritty_terminal::vte::ansi::Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
            background: alacritty_terminal::vte::ansi::Rgb { r: 0, g: 0, b: 0 },
            supports_kitty_keyboard: true,
        };
        let claude_launch = ClaudeLaunch {
            settings_json: "{}".into(),
            socket_path: PathBuf::from("/tmp/unused.sock"),
        };
        let clipboard = Clipboard::start(app_events.clone()).unwrap();
        App::new(
            host,
            app_events,
            clipboard,
            claude_launch,
            Rect::new(0, 0, 160, 48),
            Path::new("/tmp"),
            ProjectStore::load(Path::new("/nonexistent/projects.json")).unwrap(),
        )
    }

    #[test]
    fn new_agents_start_in_the_launch_folder_not_the_selected_agents() {
        let mut app = app_without_processes();
        let elsewhere = Path::new("/somewhere/else");
        let agent = app.workspace.add_agent("api", elsewhere);
        app.select_in_overview(agent);
        app.run(Command::NewAgent);
        let Some(PromptKind::NewAgent(form)) = app.prompt.as_ref().map(|prompt| &prompt.kind)
        else {
            panic!("the new-agent prompt didn't open");
        };
        assert_eq!(form.directory.text(), "/tmp");
        // A new terminal still starts next to the agent.
        app.prompt = None;
        app.run(Command::NewTerminal);
        let Some(PromptKind::NewTerminal(form)) = app.prompt.as_ref().map(|prompt| &prompt.kind)
        else {
            panic!("the new-terminal prompt didn't open");
        };
        assert_eq!(form.directory.text(), "/somewhere/else");
    }

    /// An app with one project, `/code/app` on master, with an `api` worktree inside it.
    fn app_with_a_project() -> App {
        let mut app = app_without_processes();
        app.project_listings = vec![ProjectListing {
            root: PathBuf::from("/code/app"),
            root_branch: Some("master".into()),
            worktrees: vec![crate::worktree::Worktree {
                branch: "api".into(),
                path: PathBuf::from("/code/app/.dispatcher/worktrees/api"),
            }],
            problem: None,
        }];
        app
    }

    const API_WORKTREE: usize = 1;

    #[test]
    fn project_folders_sit_between_agents_and_terminals_in_the_overview() {
        let mut app = app_with_a_project();
        let agent = app.workspace.add_agent("app", Path::new("/code/app"));
        let terminal = app.workspace.add_terminal(Path::new("/code"), None, None);
        assert_eq!(
            app.overview_items(),
            [
                OverviewEntry::Item(agent),
                OverviewEntry::Folder(0),
                OverviewEntry::Folder(API_WORKTREE),
                OverviewEntry::Item(terminal),
            ]
        );
        app.overview_selection = 2;
        assert_eq!(app.selected_overview_item(), None);
        assert_eq!(
            app.selected_overview_entry(),
            Some(OverviewEntry::Folder(API_WORKTREE))
        );
    }

    #[test]
    fn reopening_a_worktree_shows_the_agent_already_working_there() {
        let mut app = app_with_a_project();
        app.workspace.add_agent("app", Path::new("/code/app"));
        let api = app
            .workspace
            .add_agent("api", Path::new("/code/app/.dispatcher/worktrees/api/src"));
        app.run(Command::ReopenFolder(API_WORKTREE));
        assert_eq!(
            app.view,
            View::Agent {
                agent: api,
                focus: PaneFocus::Main
            }
        );
        assert_eq!(app.workspace.agents.len(), 2);
    }

    #[test]
    fn a_worktree_in_use_or_a_main_checkout_is_never_offered_for_removal() {
        let mut app = app_with_a_project();
        app.workspace.add_terminal(
            Path::new("/code/app/.dispatcher/worktrees/api"),
            Some("npm run dev".into()),
            None,
        );
        app.run(Command::RemoveWorktree(API_WORKTREE));
        assert!(app.prompt.is_none());
        assert_eq!(
            app.notice.as_deref(),
            Some("close dev first: it's working in this worktree")
        );
        app.run(Command::RemoveWorktree(0));
        assert!(app.prompt.is_none());
        assert_eq!(
            app.notice.as_deref(),
            Some("a project's main checkout can't be removed")
        );
    }

    #[test]
    fn removing_an_unused_worktree_asks_first() {
        let mut app = app_with_a_project();
        app.run(Command::RemoveWorktree(API_WORKTREE));
        let Some(PromptKind::Confirm(confirmation)) =
            app.prompt.as_ref().map(|prompt| &prompt.kind)
        else {
            panic!("no confirmation was asked");
        };
        assert_eq!(
            confirmation.action,
            ConfirmAction::RemoveWorktree {
                main: PathBuf::from("/code/app"),
                path: PathBuf::from("/code/app/.dispatcher/worktrees/api"),
            }
        );
    }

    #[test]
    fn the_selection_stays_on_its_row_when_project_rows_come_and_go() {
        let mut app = app_with_a_project();
        let terminal = app.workspace.add_terminal(Path::new("/code"), None, None);
        app.select_in_overview(terminal);
        let mut more = app.project_listings.clone();
        more[0].worktrees.insert(
            0,
            crate::worktree::Worktree {
                branch: "aaa".into(),
                path: PathBuf::from("/code/app-aaa"),
            },
        );
        app.replace_project_listings(more.clone());
        assert_eq!(app.selected_overview_item(), Some(terminal));

        // On a folder row, the selection follows that folder.
        app.select_overview_entry(OverviewEntry::Folder(2));
        let selected_path = |app: &App| match app.selected_overview_entry() {
            Some(OverviewEntry::Folder(index)) => app.project_folders()[index].path.clone(),
            other => panic!("expected a folder, got {other:?}"),
        };
        let api = PathBuf::from("/code/app/.dispatcher/worktrees/api");
        assert_eq!(selected_path(&app), api);
        more[0].worktrees.remove(0);
        app.replace_project_listings(more);
        assert_eq!(selected_path(&app), api);
    }

    #[test]
    fn a_removed_worktrees_selection_goes_to_its_main_checkout_not_the_next_row() {
        let mut app = app_with_a_project();
        app.workspace.add_terminal(Path::new("/code"), None, None);
        app.select_overview_entry(OverviewEntry::Folder(API_WORKTREE));
        let mut without_api = app.project_listings.clone();
        without_api[0].worktrees.clear();
        app.replace_project_listings(without_api);
        assert_eq!(
            app.selected_overview_entry(),
            Some(OverviewEntry::Folder(0))
        );
    }

    #[test]
    fn clicks_on_folder_rows_wait_for_the_redraw_after_the_rows_change() {
        let mut app = app_with_a_project();
        let row = Rect::new(0, 5, 160, 1);
        app.click_targets = vec![
            ClickTarget {
                area: row,
                command: Command::ReopenFolder(API_WORKTREE),
            },
            ClickTarget {
                area: Rect::new(0, 0, 10, 1),
                command: Command::ShowOverview,
            },
        ];
        app.replace_project_listings(app.project_listings.clone());
        let commands: Vec<Command> = app
            .click_targets
            .iter()
            .map(|target| target.command)
            .collect();
        assert_eq!(commands, [Command::ShowOverview]);
    }

    #[test]
    fn a_worktree_being_removed_cant_be_reopened_or_removed_again() {
        let mut app = app_with_a_project();
        app.removing_worktrees
            .insert(PathBuf::from("/code/app/.dispatcher/worktrees/api"));
        app.run(Command::RemoveWorktree(API_WORKTREE));
        assert!(app.prompt.is_none());
        assert_eq!(
            app.notice.as_deref(),
            Some("worktree api is still being removed")
        );
        app.notice = None;
        app.run(Command::ReopenFolder(API_WORKTREE));
        assert!(app.workspace.agents.is_empty());
        assert_eq!(
            app.notice.as_deref(),
            Some("worktree api is still being removed")
        );
    }

    #[test]
    fn plain_ctrl_g_opens_the_overview_but_other_ctrl_keys_reach_programs() {
        let app = app_without_processes();
        let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        let ctrl_shift = |c| {
            KeyEvent::new(
                KeyCode::Char(c),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT,
            )
        };
        assert_eq!(
            app.shortcut_command(&ctrl('g')),
            Some(Command::ShowOverview)
        );
        assert_eq!(
            app.shortcut_command(&ctrl_shift('g')),
            Some(Command::ShowOverview)
        );
        for passed_through in ['w', 't', 'n', 'b', 'c', 'r'] {
            assert_eq!(
                app.shortcut_command(&ctrl(passed_through)),
                None,
                "Ctrl+{passed_through} must reach the program"
            );
        }
        assert_eq!(
            app.shortcut_command(&ctrl_shift('t')),
            Some(Command::ToggleFocus)
        );
    }

    #[test]
    fn presses_go_to_programs_that_asked_for_the_mouse() {
        // claude's fullscreen view, vim with mouse=a, and click-only programs.
        for mode in [
            TermMode::MOUSE_MOTION | TermMode::SGR_MOUSE,
            TermMode::MOUSE_DRAG,
            TermMode::MOUSE_REPORT_CLICK,
        ] {
            assert!(program_wants_the_mouse(TermMode::default() | mode));
        }
        // A shell, and less on the alternate screen: dispatcher selects.
        assert!(!program_wants_the_mouse(TermMode::default()));
        assert!(!program_wants_the_mouse(
            TermMode::default() | TermMode::ALT_SCREEN
        ));
    }

    #[test]
    fn the_wheel_goes_to_programs_that_asked_for_the_mouse_first() {
        // claude's fullscreen view: the alternate screen, alternate scroll (on by default) and the mouse.
        let claude_fullscreen = TermMode::default()
            | TermMode::ALT_SCREEN
            | TermMode::MOUSE_MOTION
            | TermMode::SGR_MOUSE;
        assert_eq!(
            wheel_action(claude_fullscreen),
            WheelAction::ReportToProgram
        );
        assert_eq!(
            wheel_action(TermMode::default() | TermMode::MOUSE_REPORT_CLICK),
            WheelAction::ReportToProgram
        );
        // less and man: the alternate screen without the mouse.
        assert_eq!(
            wheel_action(TermMode::default() | TermMode::ALT_SCREEN),
            WheelAction::ArrowKeys
        );
        // A shell on the normal screen.
        assert_eq!(wheel_action(TermMode::default()), WheelAction::ScrollBack);
    }

    fn process_running(command_line: &str) -> bool {
        std::process::Command::new("pgrep")
            .args(["-f", command_line])
            .output()
            .is_ok_and(|output| output.status.success())
    }

    #[test]
    fn quitting_waits_for_a_closed_process_that_ignores_the_hang_up() {
        // Like claude, it ignores SIGHUP, so stopping it takes the SIGTERM step too.
        const MARKER: &str = "sleep 60617";
        // Only the exec'd sleep, not the shell that sets the trap first.
        let trap_set = || process_running(&format!("^{MARKER}$"));
        let mut app = app_without_processes();
        let terminal = app.workspace.add_terminal(
            Path::new("/tmp"),
            Some(format!("trap '' HUP; exec {MARKER}")),
            None,
        );
        app.start_process(terminal).unwrap();
        let started = Instant::now();
        while !trap_set() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "{MARKER} never started"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        app.confirm(ConfirmAction::CloseTerminal(terminal));
        app.shutdown();
        assert!(
            !trap_set(),
            "the closed terminal's process outlived dispatcher"
        );
    }

    #[test]
    fn a_quit_signal_quits_without_asking() {
        let mut app = app_without_processes();
        app.handle(AppEvent::QuitSignal("SIGHUP"));
        assert!(app.should_quit);
        assert!(app.prompt.is_none());
    }
}
