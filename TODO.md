# TODO

What's done and what's left. Details and reasons for each change are in `AI_JOURNAL.md` (newest first).

---

## Done ✅
- [x] **Milestone 0, setup:**
  - Rust toolchain (Homebrew rustup);
  - `cargo init --vcs none`;
  - `.gitignore`;
  - `AI_JOURNAL.md`.
- [x] **Milestone 1, terminal engine spike:**
  - alacritty_terminal PTYs;
  - rendering that keeps your iTerm2 colors;
  - key encoding (legacy + kitty, Shift+Enter);
  - bracketed paste;
  - host color query;
  - clean shutdown (SIGHUP → SIGTERM → SIGKILL);
  - startup in under 10ms.
- [x] **Milestone 2, views from the canvas:**
  - tabs, agent view, linked terminal, standalone terminal view;
  - prompt bar (new agent, new terminal, link);
  - close, restart and unlink, with confirmations;
  - mouse clicks;
  - overview list and TERMINALS strip.
- [x] **Milestone 4, claude status through hooks:**
  - ◐ ▲ ✓ ○ ✕ everywhere;
  - "▲ N waiting" badge;
  - alert banner;
  - next waiting (⌃⇧N, tab);
  - quick answer 1-3;
  - Esc-interrupt detected through claude's window title;
  - stale-socket cleanup.
- [x] **Multiple shells next to an agent** (item 1 below).
- [x] **Plain Ctrl+G opens the overview** (claude was opening vi on it).
- [x] **Scroll wheel** (2026-11-27):
  - claude's fullscreen transcript scrolls (wheel reports go to programs that asked for the mouse);
  - shells scroll their history, with a "↑ N lines back" chip in the header;
  - less and man still get arrow keys;
  - typing or pasting returns to live output.
- [x] **Standard rustfmt formatting and CI** (2026-11-27): `.github/workflows/ci.yml` runs format → clippy → build → tests on macOS for pushes to `master` and for pull requests, plus a separate `cargo audit` job for security advisories.
- [x] **Follow-up tag** (2026-11-27): a reply ending with a question shows `✓ DONE   ? follow-up` (and `?` in the tab and the overview). It doesn't count as waiting, so the badge, the alert banner and ⌃⇧N are only for agents that are actually blocked.
- [x] **Overview selection** is clearly visible on your iTerm2 theme.
- [x] **New-agent name placeholder** shows the real name it will get.
- [x] **New agent asks for the folder first, with Tab completion** (2026-11-28): zsh-style. One match is filled in with `/`; several fill their shared prefix and are listed, and Tab/Shift+Tab cycle them. Enter checks the folder and moves on to the name, and Esc on the name goes back to the folder.
- [x] **Slow typing investigated** (2026-11-28):
  - **Always-on slow-input logging.** `slow second:` lines in `dispatcher.log` split each slow key into queued / handling / waiting for the program / drawing.
  - **Frames are written to iTerm2 from their own thread.** A slow host no longer holds up keys.
  - **Each hook report is read on its own thread.** One stalled hook no longer delays the others.
- [x] **Two serious code-review findings fixed** (2026-11-29):
  - out-of-order hook reports could leave an agent on the wrong status;
  - Tab in a big folder froze the app.
- [x] **Whole-repo code review: six fixes** (2026-11-29):
  - a tool finishing in parallel no longer hides another call's permission prompt;
  - a refused thread start no longer kills the hook listener;
  - after Esc, a late hook report can't bring back ◐ WORKING;
  - after a crash, no frame lands on your shell, and a crash on a background thread quits instead of running on invisibly;
  - closing or restarting a process, then quitting at once, no longer orphans it;
  - SIGHUP (closing the iTerm2 tab) and SIGTERM go through the normal shutdown.
- [x] **A different agent name makes a git worktree** (2026-11-29). A name other than the folder's own gives:
  - the repo's existing worktree on that branch, offered by Tab in the name field;
  - or a new local branch and worktree in `<repo>/.dispatcher/worktrees/<name>`, started from origin's default branch. Nothing is pushed.

  `.dispatcher/` ignores itself through its own `.gitignore`. Closing an agent keeps its worktree; reopen or remove it from PROJECTS in the overview.
- [x] **Click-drag copies, as in tmux** (2026-11-30):
  - in shells, dispatcher highlights the drag and copies on release. The highlight stays until your next click, key or paste. Double-click copies a word, triple-click a line;
  - programs that asked for the mouse (claude fullscreen, vim with `mouse=a`) get the press, drag and release, and select for themselves;
  - their OSC 52 copies reach the macOS clipboard through pbcopy.
- [x] **New agents start in the launch folder** (2026-11-30), not the selected agent's folder or worktree. New terminals still start next to the current agent.
- [x] **Projects** (2026-11-30). Every repo an agent is started in is remembered in `~/.dispatcher/projects.json`. The overview's PROJECTS section lists each one with its worktrees indented:
  - Enter starts a fresh claude there, or shows the agent already there;
  - `x` removes a worktree's folder and keeps its branch.

  Follow-ups not built yet: forgetting a project from the list, and refreshing worktrees made outside dispatcher while it runs (they show after a relaunch).

  Code-review nits, not fixed (2026-11-30):
  - ~~Two dispatcher instances can overwrite each other's `projects.json`~~ fixed 2026-12-01 with a lock.
  - An agent in a detached-HEAD worktree counts as working in the main checkout.
  - The in-use check uses each item's starting folder, so a shell that `cd`'d into a worktree isn't seen.
  - Folder rows that don't fit on screen can still be selected; the overview doesn't scroll.
  - A single click on a folder row starts claude, where a click on an agent row only opens it.
  - Once a worktree is removed, its kept branch can't get a new worktree from dispatcher ("branch already exists").
  - Each overview frame rebuilds the folder list several times (fine at today's sizes).
  - A worktree can be removed while the claude just closed in it is still stopping.
  - Saving a project waits on the file lock on the UI thread, so a suspended dispatcher holding it would freeze another one.
  - Reopening a main checkout can open an agent whose new worktree is still being made, or failed.
  - Reopening a folder doesn't make the agent's name unique (two `api` worktrees in different repos).
  - ⌃⇧W does nothing on a folder row, while `x` removes the worktree.
- [x] **Your `~/.zshrc`** skips the tmux picker inside dispatcher.
- [x] **`git init` and first commits** (done by you).

---

## 1. Multiple shells next to an agent ✅ done (2026-11-27)
Built as option A, "focused shell grows". See the top entry in `AI_JOURNAL.md`. Possible follow-ups:
- [ ] A keyboard way to link an *existing* terminal when an agent already has shells. "+ link terminal" only appears while an agent has none.
- [ ] Listening ports in each shell header (":3000"), which arrives with milestone 5.

---

## 1b. Plannotator reviews (planned, not started)

**Problem.** Plannotator hooks claude's ExitPlanMode permission request, opens the plan in its web UI, and ends claude's turn. Your decision comes back later as a new prompt. Today dispatcher flashes ▲ NEEDS INPUT ("Allow ExitPlanMode?"), then shows **✓ DONE** for the whole time the plan waits in review. That's wrong: the agent is waiting on you.

- [ ] **First, confirm the event order.** Run one real plannotator review with `DISPATCHER_LOG_HOOKS=1` and write down the order of PreToolUse / PermissionRequest / PostToolUseFailure / Stop, and the prompt that arrives with the decision. Subscribe to `PostToolUseFailure` if the review's "not approved yet" result only shows up there.
- [ ] **"▲ IN REVIEW" status** (`src/agent_status.rs`):
  - When a turn includes `ExitPlanMode` or plannotator's own tool (`mcp__plannotator__plannotator`, used for code reviews and annotations) and then ends without plannotator's answer, the agent becomes IN REVIEW.
  - Its attention message is "plan waiting for review in Plannotator".
  - It counts as waiting: the "▲ N waiting" badge, the alert banner, ⌃⇧N and tab, and the overview row all include it.
  - It clears on the next UserPromptSubmit, which is plannotator delivering the decision, and the agent goes to ◐ WORKING.
- [ ] **Open the review in the browser.**
  - Plannotator's result text includes the review URL (`http://localhost:<port>`). Keep the latest URL per agent.
  - One key, plus a click on the banner or header, runs `open <url>`. Pick a key that doesn't clash with programs; Enter on the banner is a candidate.
  - If no URL was captured, say so loudly in a notice rather than doing nothing.
- [ ] **Verify end to end, then write unit tests:**
  - a real plan review shows ▲ IN REVIEW;
  - the key opens the right page;
  - approving moves the agent to ◐ WORKING.

  Unit tests come afterwards, for the event-sequence → status mapping and for extracting the URL.

**Showing plannotator *inside* dispatcher was considered and rejected for the TUI:**
- A browser engine in the terminal (Carbonyl or Browsh) renders it blocky and worse than the browser.
- An inline iTerm2 screenshot is read-only, so you can't annotate or approve.
- Rebuilding its view natively duplicates plannotator and breaks whenever its API changes.

If rich web panes inside dispatcher become important, that's the case for the desktop-app routes (Tauri or native), where a pane can host a web view directly.

---

## 2. Milestone 3: persistence and resume
- [ ] Save agents, terminals, links and the last view to `~/.config/dispatcher/state.json` after every change (temp file + rename). No secrets.
- [ ] Start claude with `--session-id <uuid>`. Store `claude_session_id` and `has_conversation`. Follow the `session_id` in hook payloads after `/clear` or `/resume`.
- [ ] Relaunch:
  - agents use `claude --resume <id>`, or the same `--session-id` when there was no conversation yet (`--resume` fails on an empty ID);
  - plain shells start fresh;
  - terminals with a command come back **stopped**, with restart one key away.
- [ ] A corrupt state file stops startup with its path and the parse error. Never overwrite it silently.
- [ ] Agents in a worktree resume from their worktree path (their saved cwd), so `claude --resume` finds the session there.

## 3. Milestone 5: overview tiles
- [ ] Replace the agent list with the canvas's tile grid (3×2 at the design size, reflowing with the number of agents).
- [ ] Tile body: a live crop of the bottom of that agent's real screen.
- [ ] Tile header: glyph, name, "claude", time in status. It fills with the alert color when the agent needs input.
- [ ] Tile footer: linked shell(s), or "+ link". Clicking a tile opens it; the selected tile gets a bright outline.
- [ ] TERMINALS strip: listening ports (":3000") by polling `lsof -nP -iTCP -sTCP:LISTEN` and `ps` every 3s and matching each terminal's process tree, plus uptime.

## 4. Milestone 6: polish
- [x] OSC 52: copying from claude or vim reaches the system clipboard (done 2026-11-30, through pbcopy rather than iTerm2).
- [x] Forward mouse clicks and drags to programs that turned on mouse reporting (done 2026-11-30).
- [ ] Mouse follow-ups (2026-11-30):
  - dragging past a pane's top or bottom edge doesn't scroll it, as tmux does;
  - hover motion (no button held) isn't forwarded to programs in mode 1003.
- [ ] Focus events: send `CSI I` / `CSI O` when switching panes, to programs that asked for them.
- [ ] Bell marks a session as needing attention.
- [ ] `?` help screen listing the keys.

---

## Decisions waiting on you
- [ ] **Alert banner placement.** It currently replaces the key-hint bar. The canvas gives it its own row, but that would resize every PTY whenever an alert comes or goes. Keep it, or switch?
- [ ] **Shortcuts: plain Ctrl or Ctrl+Shift** (parked). **Ctrl+G is already plain** (2026-11-27): it opens the overview, and Ctrl+Shift+G still works too. With plain Ctrl, programs inside would also lose:
  - Ctrl+W: delete-word in zsh and claude;
  - Ctrl+T: claude's todo list, zsh's transpose;
  - Ctrl+N: zsh's next-history;
  - Ctrl+B: zsh's back-one-character.

  Middle ground: plain Ctrl for N, T and B, keep Ctrl+Shift+W for close.

## Worktree code-review nits (2026-11-29, not fixed yet)
- [ ] **Name-step order.** The folder-name Label rule runs before the existing-worktree lookup. If another worktree's branch has the same name as the current folder, Tab offers it, but Enter starts a plain agent in the current folder.
- [ ] **claude failing to start after the worktree is ready** leaves a NOT RUNNING agent that nothing can start again. Enter only restarts exited processes, and the notice clears on the next key. Keep the error on the agent, and let Enter start a NotStarted one.
- [ ] **During setup the agent's cwd is the picked folder.** A terminal opened next to it in that window stays in the main checkout. The worktree path is known up front, so use it.
- [ ] **Quit doesn't count worktrees being created.** It quits without asking, and git can die partway; if that happens after `-b`, retrying the name fails with "already exists".
- [ ] **`check-ref-format` errors.** Every failure becomes "'X' can't be a branch name", even when git couldn't run (e.g. a moved main checkout).
- [ ] **DRY:** `agent_badge` now builds the same plain `AgentBadge` three times. Extract a constructor.
- [ ] **`git worktree list` and `canonicalize` of each worktree run on the key thread.** A worktree on a slow or auto-mounted volume would stall the UI.

## Click-drag code-review nits (2026-11-30, not fixed yet)
- [ ] **OSC 52 from any pane.** Every program, in any pane, can replace the clipboard without a word: a background log or a `cat` of untrusted output included. Accept it only from the focused pane, or show a notice when it happens.
- [ ] **Middle and right presses don't focus the pane.** Only a left press runs the Focus target, so the program gets the press while keys still go to the other pane. `mouse_down`'s doc comment says a press focuses.
- [ ] **A quick click back on a drag's start cell counts as a double-click.** It then replaces the copied range with a word. Reset `ClickCounter` once a press becomes a drag, as iTerm2 and alacritty do.
- [ ] **The cursor cell at a selection's end isn't highlighted, but is copied.** `contains_cell` keeps alacritty's "don't invert the block cursor" rule. Pass `CursorShape::Hidden`, since iTerm2 draws the cursor.

## Smaller code-review findings (2026-11-29, not fixed yet)
- [ ] **Slow-key log:** any output from the program counts as a key's answer, so lag while claude streams can be missed. Count only a cursor move, or a change to the character under the cursor.
- [ ] **`waited … for session N's screen` lines:** no once-a-second limit, and each is written while the lock is held. Fold them into the `slow second:` line.
- [ ] **Frame writer:** starts each frame with an empty buffer. (The crash half is fixed.)
- [ ] **Log wording:** "got no output" repeats the session id once per key, and the key total includes keys that never showed up.
- [ ] **Folder field:**
  - a long path pushes the name field off the right edge;
  - leading or trailing spaces break Tab but not Enter;
  - `.` and `..` don't complete;
  - the `+N` count hides the key hints at 1,000+ matches.
- [ ] **Tests:**
  - `TempTree::new` panics when given files but no folders;
  - `tab_keeps_relative_and_home_paths_as_typed` fails when your home folder has only hidden folders.
- [ ] **Tab in the folder field:**
  - says "no matching folders" for a folder it can't read; it should say why;
  - always completes from the end of the text, wherever the cursor is.
- [ ] **Slow-input log:**
  - the last slow second before quitting is never written;
  - a report only comes out when the next event arrives;
  - keys sent to a program that then exits are reported as "got no output".
- [ ] **Also from the whole-repo review (2026-11-29):**
  - `reports_keep_the_order_their_hooks_started_in` relies on a 30 ms sleep and could fail on a loaded CI runner;
  - when `dispatcher hook` can't read claude's stdin, the error says "sending the hook to dispatcher";
  - "first frame drawn N ms after launch" measures when the main loop handled the event, not when the frame was written;
  - silent keys (a password prompt, an ignored key) count as "got no output", and towards the key total.

## Known limits (not scheduled)
- The "? follow-up" tag is a heuristic: the reply's last line ends with `?`. Only permission prompts and question dialogs count as ▲ NEEDS INPUT.
- Declining a permission prompt with plain "No" or Esc leaves the agent on ▲ NEEDS INPUT until the next prompt. Confirmed 2026-11-29: no hook fires, and `apply_title` only clears a working agent. Declining *with feedback* is fine: claude's next tool clears it.
- While a permission prompt is open, a tool that *starts* (PreToolUse) clears it, because that's how claude moving on after a decline looks. A parallel tool whose start is reported after the other call's prompt would clear it too. That's rare: the prompt only comes after its own call's PreToolUse hook has finished.
- Every new folder shows claude's "trust this folder?" dialog once, before status hooks run there.
- **The typing lag in real use isn't reproduced yet.** The logs will show where the time goes next time it happens.
- **Deferred from the 2026-11-28 typing work,** because the test runs showed no effect:
  - typing and drawing still wait for a program's screen lock while its output is being read;
  - every output event from a background session still wakes the main loop and redraws.

  Revisit if `waited … for session N's screen` lines or a `queued` time show up in the log.

## Optional, for you
- [ ] Add `export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"` to your shell profile to run `cargo` yourself. The second folder is where `cargo audit` is installed. Neither is in any of your shell profiles yet.
- [x] `git init` and a first commit (done by you: "[first commit]", "[basic run] …").
