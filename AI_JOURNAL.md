# AI Journal

What was built in dispatcher, why, and with which tools. Newest entries first.

---

## 2026-11-27 20:05 EST: TODO.md, with a plan for multiple shells per agent

**Why.** The user wants several shells next to one agent, but asked for a plan only, plus a file tracking everything else that's still open.

**What happened:**
- I'd started the change in `src/workspace.rs` and `src/ui/layout.rs`. The user then said not to build it yet, so both files were restored exactly as they were.
- `cargo test` (50 pass), clippy and the release build were rerun clean, so there's no net code change.

**Added `TODO.md`:**
- The multiple-shells plan: three layouts (stacked in the side column, recommended; tabs in the side pane; a drawer under the agent), a file-by-file build path for the stacked option, and its verification steps.
- Milestones 3, 5 and 6.
- Decisions waiting on the user (banner placement, plain-Ctrl shortcuts), known limits, and optional setup.

---

## 2026-11-27 19:55 EST: Overview selection was invisible on the user's theme

**Report.** "I can't seem to select a terminal or an agent" in the overview.

**Diagnosis:**
- The user's iTerm2 sessions in the log (identified by `kitty keyboard true`) show their keys arriving normally.
- In the test rig, Up/Down did move the selection and clicking rows did open them, so the logic was fine.
- The cause was contrast. The selection background was the design's panel color `#1c2129`, and iTerm2 reports the user's background as `#15191e`, so the highlight was practically invisible. A selected terminal in the TERMINALS strip had no other marker.

**Fix:**
- A new `theme::SELECTED` (`#34404f`) background is used for the overview selection, so it stands out on any dark theme.
- A selected terminal now also gets the `›` marker and a bright name, like agents.
- Verified in the test rig through the escape codes, which show the new background moving from the agent row to the terminal.

---

## 2026-11-27 19:45 EST: The new-agent name placeholder shows the real name

**Why.** The user found the "folder name" placeholder confusing. It read as if a folder name had to be typed, when it actually meant "left empty, the agent is named after its folder".

**Change.** The placeholder is now the exact name the agent will get, computed live from the directory field: `dispatcher` for `~/Projects/dispatcher`, `tmp` for `/tmp`, and `dispatcher-2` if that name is taken. When the field isn't an existing folder yet, it reads "name of the folder".
- `App::default_agent_name` computes it.
- `Workspace::unique_agent_name` is shared with `add_agent`, so the preview and the real name can't drift apart.

**Verified** in the test tmux for all four cases, and the tabs came out as `dispatcher` and `dispatcher-2`. 50 unit tests pass; clippy is clean.

---

## 2026-11-27 19:32 EST: Milestone 4, claude status through hooks

**Why now.** The user asked to do milestone 4 before 3. Persistence and resume are deferred.

**How status reaches dispatcher:**
- Each claude dispatcher starts gets `--settings '<json>'` with one command hook per event: SessionStart, UserPromptSubmit, Pre/PostToolUse, PermissionRequest, Notification, Stop, StopFailure, SessionEnd. Each hook runs `'<dispatcher exe>' hook`. The user's settings files are not touched.
- `dispatcher hook` (`src/claude_hooks.rs`) reads the hook JSON from stdin and sends `"<session id>\n<json>"` to the Unix socket named in `DISPATCHER_SOCKET`. Both `DISPATCHER_SOCKET` and `DISPATCHER_SESSION` are set on every claude it starts. The hook prints nothing on stdout, because claude would add stdout to its context. If something goes wrong it exits 1 with a message on stderr, which claude shows as a "hook error". Median cost is about 2.5ms per hook.
- A listener thread in the app parses each payload and posts `AppEvent::ClaudeHook`. Reports from a process that has since been replaced are ignored. The socket lives in `$TMPDIR` and is removed on quit. Leftover sockets from dead dispatchers are removed at startup.
- `src/agent_status.rs`: a pure, unit-tested mapping from event to status.
  - Statuses: Starting, Idle, Working, NeedsInput (with a question such as "Allow running `ls -d /tmp`?" or "Allow this edit to src/routes.ts?"), Done, Failed.
  - A Stop whose last line ends in "?" counts as NeedsInput.
  - `idle_prompt` and `permission_prompt` notifications are ignored: one is a 60s reminder, the other repeats PermissionRequest.
  - `since` only resets when the status actually changes.

**Findings from logging real hooks** (`DISPATCHER_LOG_HOOKS=1`):
- **Folder trust gates the hooks.** In a folder that hasn't been trusted, claude shows its "Do you trust this folder?" dialog (inside the agent pane) once `--settings` carries hooks, and runs none of them until the dialog is accepted. `~/Projects/dispatcher` had never been trusted; the user approved accepting it for testing.
- **Merging works.** Claude ran "UserPromptSubmit hooks 0/2", meaning our hook and a plugin's hook ran side by side.
- **Order for a permission prompt:** UserPromptSubmit → PreToolUse → PermissionRequest → (answer) → PostToolUse → Stop.
- **Esc-interrupt fires no Stop hook**, so status stayed Working. A timer after Esc would misfire: with claude's vim mode on, the first Esc only leaves INSERT and the turn keeps going. Claude's window title is a better signal: `◐ name` / `◑ name` while working, `✳ name` back at the prompt, including after an interrupt. So a Working agent whose title turns to `✳` becomes Idle (`AgentActivity::apply_title`), and a Stop hook still wins.

**UI** (`src/ui/status.rs` holds one badge used everywhere):
- **Tabs:** ▲ / ◐ / ✓ / ○ / ✕ glyphs.
- **Waiting badge:** "▲ N waiting" on the right, or "N more waiting" while viewing a waiting agent; clicking it jumps.
- **Agent header:** "▲ NEEDS INPUT · 2m".
- **Overview rows:** status, time and the agent's question.
- **Alert banner:** "▲ gamma needs input · Have you ever climbed…? · ⌃⇧N or click to jump there ×".
  - Deviation from the design: it replaces the key-hint bar instead of adding a row. If it took its own row, every alert coming and going would resize every PTY.
- **Next waiting:** ⌃⇧N and tab now jump to the longest-waiting agent, or show "no other agent is waiting on you".
- **Quick answer:** 1-3 in the overview sends that digit to the selected waiting agent.

**Verified end to end** (test tmux; prompts were tiny):
- SessionStart → ○ IDLE.
- "reply ok" → ◐ WORKING → ✓ DONE.
- A Bash command in accept-edits mode → ▲ NEEDS INPUT, with the badge and banner showing in another agent's view.
- Quick answer `1` from the overview approved it and the agent went → ✓ DONE.
- A question reply → ▲ NEEDS INPUT, with the question text.
- Esc Esc mid-turn → ○ IDLE.
- Banner × dismissed it (the badge stays), and ⌃⇧N jumped to the waiting agent.
- `/exit` → ✕ EXITED with "enter restart".
- On quit, nothing is left running and the socket is removed.
- Release startup: first frame in 3ms. 49 unit tests pass; clippy `-D warnings` is clean.

---

## 2026-11-27 18:58 EST: Milestone 2, views from the design canvas

**Goal.** Replace the fixed zsh + claude spike with what the "Agent terminal TUI" canvas describes: any number of claude agents and terminals, each with its own directory; tabs; an agent view with its linked terminal beside it; a prompt bar for creating things; close, restart, link and unlink.

**Structure:**
- `src/workspace.rs`: agents and terminals as plain data. No processes are held here, so milestone 3 can save and load it directly. The agent ↔ terminal link is stored only on the terminal (DRY), and an agent has at most one terminal: linking a new one unlinks the old. It also provides unique names (`api`, `api-2`) and terminal names taken from the command (`npm run storybook -- …` → `storybook`).
- `src/app.rs`: app state and behaviour.
  - Running processes are kept in `processes: HashMap<ItemId, Process>`, separate from the workspace.
  - Views are `Overview`, `Agent { agent, focus: Main | Side }` and `Terminal` (an unlinked terminal, full width; that screen isn't in the canvas).
  - Every key and click maps to one `Command` enum, so both use the same code path.
- `src/prompt.rs`: the one-line prompt bar.
  - New agent: name and directory.
  - New terminal: command (empty = interactive shell), directory, and "link to ‹agent›".
  - Link terminal, plus y/n confirmations for closing anything still running and for quitting.
  - A `TextField` with cursor editing that handles multi-byte characters.
- `src/ui/`: drawing.
  - `layout.rs` places everything. The **same function sizes the PTYs**, so a program's terminal always matches its pane, even while hidden; switching views never reflows anything. The linked terminal gets 3/8 of the width (440/1200 px in the design).
  - `bars.rs`: tab bar and key bar (prompt bar included).
  - `panes.rs`: agent view, linked-terminal header (restart, unlink, ×), exit overlay.
  - `overview.rs`: agent list and TERMINALS strip.
  - `theme.rs`: the canvas colors. Backgrounds stay iTerm2's own so the chrome matches the programs inside.
  - Every frame records click areas and pane positions, so mouse clicks and the wheel go to the right place.
- `src/paths.rs`: `resolve_directory` (expands `~`, relative paths start from the launch directory, the directory must exist) and `display_path` (shows home as `~`).

**Keys:**
- **Agent and terminal views:** ⌃⇧G overview · ⌃⇧N next agent · ⌃⇧T toggle agent/terminal focus · ⌃⇧B new terminal · ⌃⇧W close. Every other key goes to the program.
- **Overview:** enter · n · b · x · q · arrows/hjkl.
- **Pane of a finished process:** Enter restarts it.
- Ctrl+Shift+Q from the spike was removed, because the design quits from the overview.

**Deviations from the plan and why:**
- Command terminals now run `$SHELL -l -c` instead of `-l -i -c`. In interactive mode `.zshrc` can block on prompts like the tmux picker. PATH set up in `.zshrc` (nvm, `~/.local/bin`) still reaches children through dispatcher's own environment.
- "Next waiting" (⌃⇧N, tab) cycles through agents for now, because status from hooks only arrives in milestone 4.
- The overview is a simple list. The live tile grid is milestone 5.
- An idle screen is redrawn once a second, so labels like "up 42m" keep moving.

**Verified end to end** (test tmux with a clean environment; Ctrl+Shift keys and mouse clicks sent as the raw kitty / SGR sequences iTerm2 produces):
- **Agents:** created through the prompt. A bad directory shows "✕ no such directory" and keeps what was typed. The claude tab, header and `--name` all show.
- **Linked terminal:** ⌃⇧B with `python3 -m http.server 8765` opened in the side pane, and claude reflowed to the narrower width (99 of 160 columns). ⌃⇧T moved focus and typing reached claude.
- **Unlinked shell:** a separate shell (no tmux picker, thanks to the zshrc guard) curled the server and got 200. The request appeared in the linked pane's log.
- **Mouse clicks:** the overview tab; × in the TERMINALS strip (with confirmation); restart (new PID, same port); unlink (agent back to full width); "+ link terminal" (link prompt).
- **Exits:** Ctrl-C stopped the server, the pane showed "○ exited · enter restart", and Enter restarted it. A failed command showed "✕ ls exit 1" in the strip.
- **Two agents:** ⌃⇧N cycles between them. Closing an agent from its tab × leaves its terminal running, unlinked. ⌃⇧W closed first the linked terminal, then the agent.
- **Resize:** at 120×36 the panes became 74 + 45 columns.
- **Quit:** q asks for confirmation, then stops everything in about 0.8s with no orphan processes, including after the tmux server was killed.
- **Startup:** release build, first frame in 0–1ms.
- 37 unit tests pass; clippy `-D warnings` is clean.

**Still open:** the user's Ctrl+Shift check in real iTerm2 (from milestone 1). Persistence and resume are milestone 3.

---

## 2026-11-27 18:45 EST: Skip the tmux picker inside dispatcher

**Why.** The user's `~/.zshrc` opens a tmux session picker in every interactive shell that isn't already inside tmux. Inside dispatcher, every terminal would show the picker, or run `exec tmux new-session` without asking when no sessions are detached.

**Change (at the user's request).** Added `&& [[ "$TERM_PROGRAM" != dispatcher ]]` to the picker's guard in `~/.zshrc`. This works because dispatcher sets `TERM_PROGRAM=dispatcher` for its children (`src/spawn_spec.rs`). Normal iTerm2 tabs behave exactly as before.

**Verified.** `zsh -n ~/.zshrc` passes. A zsh started inside dispatcher goes straight to the prompt, and the guard still lets the picker run when `TERM_PROGRAM=iTerm.app`.

---

## 2026-11-27 18:36 EST: Milestone 0 + 1, setup and the terminal-emulation spike

**Goal.** Dispatcher is a TUI for running several claude CLI agents and real terminals side by side, across projects. Before building any UI, prove the hard part: a program running *inside* dispatcher has to look and behave exactly as it does in a plain iTerm2 tab.

**Decisions (made with the user during planning):**
- **Stack:** Rust with ratatui 0.30 (UI), crossterm 0.29 (host terminal I/O) and alacritty_terminal 0.26 (the emulator Zed uses; it also owns the PTY and the reader thread). Tauri and native Swift were also weighed. Electron was ruled out because the user wants startup under 500ms.
- **Where it runs:** directly in iTerm2, not inside tmux. App shortcuts are **Ctrl+Shift+letter**. With the kitty keyboard protocol, iTerm2 reports those separately from Ctrl+letter, so programs inside keep every Ctrl key (Ctrl-W, Ctrl-G, Ctrl-T…).
- **Scope:** claude only. Processes end when dispatcher quits, and claude conversations resume on relaunch (later milestone). Status comes from claude hooks injected with `--settings` (later milestone).
- **Designs:** the "Agent terminal TUI" design canvas defines the UX.

**What was built:**
- **Toolchain:** `brew install rustup`, `rustup default stable` (rustc 1.100.1). `cargo init --vcs none`, so no git repo was created; git is the user's.
- `src/spawn_spec.rs`: the command and environment for each child. It sets `TERM=xterm-256color`, `COLORTERM=truecolor` and `TERM_PROGRAM=dispatcher`, and removes host-terminal variables (`TMUX*`, `ITERM_*`, `LC_TERMINAL*`, `__CFBundleIdentifier`…), plus `ALACRITTY_WINDOW_ID`/`WINDOWID`, which alacritty adds. Removal uses an `/usr/bin/env -u …` wrapper, because alacritty's spawner can add variables but not remove them.
- `src/pty_session.rs`: one child in a PTY. It wraps `tty::new`, `Term` (with `kitty_keyboard: true`) and alacritty's `EventLoop`, and handles resize, scrollback and shutdown.
- `src/pty_events.rs`, `src/app_event.rs`: alacritty events are forwarded to the main loop. `PtyWrite` (device attributes, cursor position, kitty queries), color queries and size queries are answered back to the program, because programs hang without those answers.
- `src/host_colors.rs`: one startup round trip asks iTerm2 for its fg/bg colors (OSC 10/11) and whether it supports the kitty keyboard protocol (`CSI ? u`). A DA1 query marks the end of the replies. The colors are used to answer children's color queries, so claude's automatic theme is right.
- `src/terminal_view.rs`: draws the emulator grid into ratatui cells. ANSI palette colors stay palette references, so the iTerm2 theme shows through. It handles wide characters, combining marks and the cursor shape.
- `src/input_encoding.rs`: crossterm keys and pastes are encoded into bytes using the child's modes: legacy xterm, application cursor keys, kitty keyboard protocol (Shift+Enter → `CSI 13;2u`), and bracketed paste with ESC/^C stripped.
- `src/app.rs` (spike only): one zsh and one claude, full screen. Ctrl+Shift+T switches between them, Ctrl+Shift+Q quits, the mouse wheel scrolls back.
- `src/logging.rs`: logs go to `~/.config/dispatcher/dispatcher.log`, since stdout is the UI. `DISPATCHER_LOG_KEYS=1` logs every key event, to check what the host terminal sends.

**Problems found and fixed:**
- **Quit hung forever.** alacritty's `Pty` drop sends SIGHUP and then blocks on `wait()` *before* closing the PTY. claude ignores SIGHUP, and once the reader stopped, claude couldn't finish exiting either (stuck in macOS state `E`, unable to flush to an unread PTY). The fix is `stop_children`: keep reading the PTY and escalate SIGHUP → SIGTERM → SIGKILL to the child's process group. claude exits on SIGTERM, and a full quit takes about 0.9s with no orphans.

**Verified end to end** (driven in a throwaway tmux server with a clean environment, `tmux -L dtest`):
- zsh: prompt, colors, emoji, Ctrl-W, Ctrl-A, history.
- vim, less and top render, take input and restore the screen afterwards.
- claude: UI renders, typing, Ctrl-W, Shift+Enter (newline without submitting), bracketed paste, Esc (vim mode), Ctrl-C, reflow on resize.
- Ctrl+Shift+T and Ctrl+Shift+Q work when sent as kitty `CSI u`.
- Startup (release build): first frame 5–9ms after launch.
- 18 unit tests pass; `cargo clippy --all-targets -D warnings` is clean.

**Known / next:**
- The user's `~/.zshrc` opens a tmux session picker (or runs `exec tmux new-session`) in every interactive shell that isn't inside tmux. Inside dispatcher it would need a guard such as `[[ "$TERM_PROGRAM" != dispatcher ]]`. That's the user's call; the file was not edited. Because of this, command terminals will use `zsh -l -c` rather than `-l -i -c`.
- Still to confirm in real iTerm2: the Ctrl+Shift shortcuts (tmux in the test rig can't send them natively).
- Claude's permission prompt is checked in milestone 4, where status hooks need it anyway.
