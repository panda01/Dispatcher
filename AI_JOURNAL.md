# AI Journal

What was built in dispatcher, why, and with which tools. Newest entries first.

---

## 2026-11-28 16:19 EST: Tabs no longer leave old text behind in panes

**Report.** Old text stayed behind in a shell pane once its output filled the screen, as in a screenshot of the forge-gym-management side shell running `git status`. Rows came out as `iew.ts  modified:`, and fragments such as ` halah` and `ng.ts` floated on rows that should have been blank.

**Cause:**
- git starts each file row of `git status` with a TAB.
- alacritty_terminal keeps a literal `'\t'` in the cell where a tab started, so copied text keeps its tabs (`put_tab`).
- `cell_symbol` passed it on to ratatui, and ratatui's crossterm backend printed it.
- The backend prints a run of changed cells without moving the cursor, because it assumes each cell advances one column. The host terminal instead jumped to its next tab stop without erasing anything, so the rest of the row landed in the wrong columns and old text stayed visible.
- From then on, ratatui's idea of the screen no longer matched the host's. A blank row drawn over that spot sent nothing ("blank over blank"), so the old text kept floating. ` halah` was the old prompt `khalah@Mac…` with only column 0 ever redrawn.
- It only shows once a pane is full and scrolling, when rows are drawn over old text. It is not tied to the number of terminals: a single standalone terminal reproduces it.

**Reproduced first, on the unchanged code** (test tmux `-L dtest`, 160×48, one standalone shell):
- Alternating `rowN-abcdefghijklmnop` rows with `\tTABBED N` rows drew cleanly, because they landed on blank rows.
- Then 30 `\tTAB N` rows over them gave `row66-ab       TAB 1`: the old text stayed, and the new text was pushed from column 8 to column 15.
- Then 9 empty lines gave ` ow77-ab       TAB 23` on rows that should have been blank. That's the same pattern as the screenshot.

**Change:** `src/terminal_view.rs` `cell_symbol` now draws `'\t'` cells as a space, as it already did for `'\0'`, and as alacritty's own renderer does. The emulator's grid was already right; only the hand-off to ratatui was wrong.

**Verified end to end** (same rig, rebuilt release binary):
- The same three steps: every `TAB N` row read `        TAB N` at column 8, the blank rows were empty, and no tab characters were left on screen.
- `git status` twice in a shell linked to an agent (side column), over 60 lines of filler text: every row was clean.

**Then a unit test:** `tabs_are_drawn_as_spaces_not_sent_to_the_host`.

64 tests pass; fmt, clippy `-D warnings`, the release build and `cargo audit` are clean.

**Seen, not changed:** the release build warns that `rust-objcopy` can't load `libLLVM.dylib` when the toolchain's `bin` is put on PATH directly. That's a local toolchain setup issue, and it only means the binary keeps its debug info.

---

## 2026-11-27 21:48 EST: A question at the end of a reply is a follow-up, not "needs input"

**Report.** "The instance I have up is saying that it needs input, but when I go back I don't see anything for me to do."

**Diagnosis (read-only):**
- The `new_plex` agent's last reply (from its transcript) ended with "Do you want either follow-up: … or rename the Users toggle …?".
- `final_question` turned any reply whose last line ends in "?" into ▲ NEEDS INPUT. Nothing was blocking claude, so the agent showed no dialog.
- It fired on almost every turn, because the user's global instructions tell claude to end with "Should I …?" whenever it suggests more work.

**Change (the user's choice: a follow-up tag):**
- `src/agent_status.rs`:
  - a reply ending in "?" is now `Done`, and the question goes into the new `AgentActivity::follow_up`;
  - any other status change clears it, the next prompt included; the idle-prompt reminder doesn't;
  - `NeedsInput` now means only that claude is blocked (a permission prompt or a question dialog).
- Because `needs_input()` stays false for a follow-up, none of these count it: the "▲ N waiting" badge, the alert banner, ⌃⇧N or tab, and the 1-3 quick answers.
- What it looks like:
  - the agent header reads `✓ DONE · 2m   ? follow-up`;
  - the tab and the overview row start with `?` instead of `✓` (`AgentBadge::marker`, for the places with room for one glyph);
  - the overview row ends with `? follow-up · <the question>`.
- New color, `theme::FOLLOW_UP`, a bold lavender (`#c39bff`), so it reads as neither working (blue) nor blocked (amber). It isn't in the design canvas.

**Verified end to end first** (test tmux `-L dtest`, a real claude agent):
- A reply of exactly "Should I add the entry now?" showed `? dispatcher` in the tab, `✓ DONE · 0s   ? follow-up` in the header, and the question in the overview row in lavender. The tab bar had no waiting badge.
- Quick answer `1` said "dispatcher isn't waiting on you". Tab said "no other agent is waiting on you".
- In a standalone terminal view, with the agent on a follow-up, there was no alert banner: the key hints showed as usual.
- The next prompt ("Done.") cleared the tag, and the tab went back to `✓`.

**Then unit tests:**
- rewrote two tests that described the old behavior: `a_reply_ending_in_a_question_is_done_with_a_follow_up` and `an_idle_title_does_not_hide_a_follow_up_or_a_finished_turn`;
- added `a_follow_up_lasts_until_the_next_prompt` and `a_follow_up_shows_a_question_mark_where_only_one_glyph_fits`.

63 tests pass; fmt, clippy `-D warnings`, the release build and `cargo audit` are clean.

**Seen while diagnosing, not changed (waiting on the user):** pressing Esc on a permission prompt probably leaves the agent stuck on ▲ NEEDS INPUT. `apply_title` only clears a `Working` agent, and an interrupt probably fires no hook.

---

## 2026-11-27 21:37 EST: cargo audit in CI

**Why.** The user asked for `cargo audit`, which checks every crate in `Cargo.lock` against the RustSec advisory database.

**Change:**
- `.github/workflows/ci.yml` has a second job, `audit`. It runs on `ubuntu-latest` and installs `cargo-audit` with `taiki-e/install-action@v2` (a prebuilt binary, which is fast), then runs `cargo audit`.
- It's a separate job so that a newly published advisory fails on its own, without hiding the format, lint, build and test results. It only reads `Cargo.lock`, so it doesn't need the macOS runner.
- `cargo-audit` 0.23.0 is installed on the user's Mac in `~/.cargo/bin` (they asked for a normal install). That folder isn't on their PATH yet; see the "Optional, for you" item in `TODO.md`.

**Verified:**
- `cargo audit` locally: 1571 advisories loaded, 215 crates scanned, nothing found, exit 0.
- The workflow parses, with both jobs and their steps.

---

## 2026-11-27 21:29 EST: Standard rustfmt formatting, and CI

**Why.** The code had been formatted by hand in a house style (lines up to about 140 characters, one-line struct literals, `},` after match-arm blocks), and no `rustfmt.toml` described it. Default `cargo fmt --check` flagged 258 places across all 23 source files. The user chose the standard: rustfmt with its defaults, the most common choice in Rust. They also asked for CI covering build, format, and unit and integration tests.

**Change:**
- Ran `cargo fmt` with no config file. All 23 files changed, layout only (+1619 / −432 lines); no code changed.
- New `.github/workflows/ci.yml` (GitHub Actions). It runs on every push to `master` and on every pull request, and a newer push cancels a run still going. Runner: `macos-latest`, since dispatcher targets macOS and uses Unix PTYs and sockets; the repo is public, so macOS minutes are free. The steps run cheapest first and stop at the first failure:
  1. `cargo fmt --check`
  2. `cargo clippy --locked --all-targets -- -D warnings`. Clippy wasn't in the user's list, but the project already treats it as a gate (see earlier entries).
  3. `cargo build --locked --release`
  4. `cargo test --locked`: unit tests in `src/`, and integration tests in `tests/` once there are any (none yet).
- Tools: `actions/checkout@v7` (latest release, checked through the GitHub API), `dtolnay/rust-toolchain@stable` with rustfmt and clippy, and `Swatinem/rust-cache@v2`.
- `--locked` makes CI use the committed `Cargo.lock` and fail if it is out of date.

**Verified:**
- The workflow parses. Ruby's YAML reads `on:` as the boolean `true`, a YAML 1.1 quirk that GitHub doesn't have.
- Each `run:` step, extracted from the file and run locally as written, passed. 61 tests pass.
- No test needs anything a CI runner lacks: the tests use only `HOME` and `/tmp`.
- End-to-end smoke test of the reformatted release build in `tmux -L dtest`: a shell, wheel scrollback with the "↑ 12 lines back" chip, typing returned to live output, first frame 3 ms after launch, clean quit.
- CI itself hasn't run on GitHub yet. That happens on the user's next push.

---

## 2026-11-27 21:22 EST: The scroll wheel scrolls claude and shell output

**Report.** The user wanted the mouse wheel to scroll back through claude's output and through terminal output.

**Root cause:**
- The wheel code (`App::scroll_pane_at`) checked the alternate screen first: alternate screen meant 3 arrow keys, and a program that had asked for the mouse got nothing.
- The user's `~/.claude/settings.json` has `"tui": "fullscreen"`. In that mode claude 2.1.332 runs on the alternate screen *and* turns on mouse tracking. This was read from the binary, read-only: `altScreenMouseTracking`, `MOUSE_SGR`, `wheelUp`, `CLAUDE_CODE_DISABLE_MOUSE`.
- So every wheel tick reached claude as Up/Down arrows (prompt history or cursor moves), and its transcript never moved.

**Change (option B of three; A was the routing fix alone, C also forwards clicks and drags):**
- `src/app.rs`: `wheel_action(mode)` decides in the order iTerm2 and alacritty use:
  1. the program asked for the mouse → a wheel report;
  2. alternate screen + alternate scroll → 3 arrow keys (less, man);
  3. otherwise → dispatcher's own scrollback, 3 lines a tick.
- **One report per wheel event**, at the cell relative to the pane. That is exactly what claude would get from iTerm2 directly, and claude does its own acceleration (about a line per event).
- `src/input_encoding.rs`: `encode_wheel_report` produces SGR (`CSI < 64/65 ; x ; y M`, plus 4/8/16 for Shift/Alt/Ctrl) or the legacy `CSI M` bytes, which can't reach past cell 223 (dropped, as xterm does).
  - UTF-8 mouse mode (1005) is not supported.
  - Pixel mode (1016) is also out: alacritty_terminal doesn't recognize it, so claude falls back to SGR cells.
- `src/pty_session.rs`:
  - `send_typed` jumps to the live screen and then writes; keys and now **pastes** both use it;
  - `scrollback_offset` returns the number of lines the view sits above the live screen.
- `src/ui/panes.rs`: while a pane shows history, its header gets a `↑ 88 lines back` chip (bright bold on `SELECTED`). It goes in the header, not over the output, so it never hides program text. It works for agents too, so claude in non-fullscreen mode would get it for free.
- **Collapsed shells:**
  - they take no wheel events, since their tail rows don't line up with the program's screen;
  - a shell that collapses while scrolled back jumps to the bottom first (`focus_in_agent_view`), so its tail always shows the newest lines.

**Verified end to end first** (test tmux `-L dtest`, 160×48, clean env, wheel sent as the SGR sequences iTerm2 produces):
- **claude (fullscreen):** after it printed 1-200, wheel up scrolled the transcript all the way to the banner, and wheel down returned to "200". The prompt stayed empty the whole time.
- **Standalone shell:** after `seq 1 500`, 5 ticks moved the view exactly 15 lines and showed "↑ 15 lines back". Wheel down to the bottom, a typed key, and a bracketed paste each returned to live output and cleared the chip.
- **Encoding:** `cat -v` with `?1000h ?1006h` printed `^[[<64;41;19M` for a tick at screen cell 41,21, which is relative to the pane. Shift+Ctrl came through as 84. With `?1006l` it printed the legacy `` ^[[M`I3 ``.
- **less:** 2 ticks down moved 6 lines and 1 up moved 3, with no chip.
- **Linked shells:**
  - the wheel over a collapsed shell changed nothing;
  - scrolling the expanded zsh-3 and then clicking zsh-2 collapsed zsh-3 to its newest lines;
  - re-expanding zsh-3 showed live output with no chip;
  - the chip keeps the focused header's panel background around it.
- **Startup:** first frame 9 ms after launch.

**Then unit tests:**
- `wheel_reports_use_sgr_when_the_program_asked_for_it`;
- `legacy_wheel_reports_stop_at_the_protocols_last_cell`;
- `the_wheel_goes_to_programs_that_asked_for_the_mouse_first` (covers the claude fullscreen case);
- `the_scrollback_chip_only_shows_in_history`.

61 tests pass; `cargo clippy --all-targets -D warnings` is clean.

---

## 2026-11-27 20:35 EST: TODO.md shows finished work too

**Why.** The user noted that much of the work was done but `TODO.md` didn't show it. The file had only ever listed the work still remaining.

**Change:**
- Added a "Done ✅" section: milestones 0, 1, 2 and 4, multiple shells, plain Ctrl+G, the overview selection fix, the name placeholder, the zshrc guard, and `git init`.
- Ticked `git init` under "Optional" (the repo now has the user's two commits).
- Each remaining item was checked against the source before being left open: persistence, tiles, ports, OSC 52, mouse forwarding, focus events, bell and help all still don't exist. The rustup PATH line still isn't in any shell profile.

---

## 2026-11-27 20:30 EST: Plannotator reviews added to TODO.md (planned only)

**Why.** The user reviews claude's plans in Plannotator. While a plan waits for review, dispatcher shows the agent as ✓ DONE, because plannotator ends claude's turn and the decision comes back later as a prompt. The user asked for a "waiting for review" status, and whether plannotator's web UI could be shown inside dispatcher.

**Findings:**
- The plannotator plugin (v0.28.56, read-only look at its `hooks/hooks.json`) hooks `PermissionRequest` on `ExitPlanMode`, `PreToolUse` on `EnterPlanMode`, and `SessionStart` (compact).
- Embedding its UI in a TUI isn't worth it: a terminal browser looks blocky, a screenshot is read-only, and a native rebuild would duplicate plannotator. Handing off to the browser is the honest TUI answer.

**What was added to `TODO.md` (item 1b), nothing built:**
1. confirm the real hook order first;
2. a "▲ IN REVIEW" status that counts as waiting and clears when plannotator's decision arrives;
3. a key or click that opens the review URL in the browser;
4. end-to-end checks before unit tests.

---

## 2026-11-27 20:20 EST: Plain Ctrl+G opens the overview

**Report.** "Sometimes when I press ctrl+g it gets into a mode where I can't do anything."

**Diagnosis:**
- The user's running dispatcher had `vi +1 /tmp/claude-501/claude-prompt-….md` as a child of the `forge-gym-management` claude.
- Plain Ctrl+G is claude's "edit prompt in external editor", and with no `$EDITOR` set it falls back to vi.
- The design labels the overview "ctrl-g", so plain Ctrl+G is what the user's hands press. Dispatcher only took Ctrl+Shift+G, so the key went through to claude.
- I read the iTerm2 session's text through AppleScript (read-only) and confirmed vi's empty buffer was showing. The way out is Esc `:q!`.

**Change (the user asked for it):**
- `App::shortcut_command` treats plain Ctrl+G as `ShowOverview`; Ctrl+Shift+G still works.
- The helper became `ctrl_letter(key, with_shift)`.
- The key bar now reads "⌃G overview".
- Trade-off: programs inside no longer receive Ctrl+G (claude's open-in-editor, nano's help, emacs's cancel). Every other Ctrl key still passes through.

**Verified end to end first** (test tmux):
- Ctrl+G sent as kitty `CSI 103;5u` (what iTerm2 sends) and as a legacy `^G`, from claude and from a shell, opened the overview each time, and no vi process started.
- Ctrl+Shift+G still works, and Ctrl+W still deletes a word in claude.

**Then a unit test:** `plain_ctrl_g_opens_the_overview_but_other_ctrl_keys_reach_programs`. 57 tests pass; clippy is clean.

---

## 2026-11-27 20:06 EST: Multiple shells next to an agent (accordion)

**Why.** The user wanted several shells beside one agent (dev server, watcher, scratch shell) instead of exactly one. They picked layout option A (stacked in the side column) and the sizing rule "focused shell grows". The look follows the updated "Terminal + linked agent" artboard: an expanded running shell, an exited one collapsed to its last lines, per-shell headers, and a "+ terminal next to …" button.

**What changed:**
- `src/workspace.rs`: `linked_terminal` became `linked_terminals(agent)`, in creation order. `link()` no longer unlinks an agent's other shells; it moves a terminal between agents.
- `src/ui/layout.rs`:
  - `pane_areas` returns the side column.
  - `side_stack(column, shells, expanded)` lays it out as an accordion: one expanded slot, the others collapsed to a header plus `COLLAPSED_LINES` (4), and the button row at the bottom. On short screens, collapsed blocks shrink to bare headers.
  - `shell_pane_size(column, shells)` returns (columns, lines).
- **Design decision: every shell of an agent keeps its PTY at the expanded size**, whichever shell is expanded. A collapsed shell only draws the tail of its screen (`render_terminal_tail` in `src/terminal_view.rs`, which ends at the last non-blank row). Moving focus therefore never resizes a PTY or makes a program redraw; sizes change only when a shell is added or removed. The agent's pane is unaffected.
- `src/app.rs`:
  - `PaneFocus::Shell(id)`, and an `expanded_shells` map (the last focused shell stays expanded while the agent has focus).
  - `next_focus()` drives ⌃⇧T as a cycle: agent → shell 1 → … → agent.
  - Unlinking or closing the focused shell returns focus to the agent.
  - `Process.exited_at` drives "✕ exit 1 · 3m".
- `src/spawn_spec.rs` / `src/pty_session.rs`: command shells start with a bright `$ <command>` line (`SpawnSpec.preface`), fed into the fresh emulator before the PTY reader starts, as every terminal in the canvas shows.
- `src/ui/panes.rs`: draws the stack. A whole collapsed header is clickable to focus and expand it, while its buttons keep their own actions. `bars.rs`: the ⌃⇧T hint names the next stop ("focus terminal" / "focus zsh-2" / "focus agent"), a small deviation from the canvas's fixed "focus agent". `overview.rs`: agent rows list every shell (`↳ zsh ● · ls ✕ exit 1`).

**Verified end to end first, as the user asked** (test tmux, 160×48). Agent alpha with three shells (zsh, zsh, `ls /definitely-missing`):
- **Layout:** two collapsed blocks of 5 rows, the expanded `ls` showing its `$` line, error and "✕ exit 1 · 1s", and "+ terminal next to alpha".
- **Focus never resizes:** `stty size` gave `34 60` in both zsh shells before and after a full ⌃⇧T cycle. Claude stayed 99 columns wide.
- **Click and restart:** clicking the collapsed `ls` header expanded and focused it, and Enter re-ran it.
- **Unlink:** unlinking the middle shell grew the others to `39 60`, and it showed as "not linked" in the strip.
- **Overview:** the row showed `↳ zsh ● · ls ✕ exit 1`. Opening `ls` from the strip landed in alpha with `ls` expanded.
- **Close:** × asked for confirmation, focus returned to the agent, and the process was gone. Quitting left nothing running.
- **Startup:** release build, 8ms.

**Then the unit tests** (6 new; 56 total pass; clippy `-D warnings` clean):
- several shells per agent;
- linking moves a shell;
- one shell fills the column;
- 3 shells → 34×60 whichever is expanded;
- a short column collapses to headers;
- the tail shows the newest lines without padding.

Two first-run failures were test problems: a 20-column emulator that wrapped a 23-character line, and comparing `shell_pane_size`'s meaningless position. The second led to the function returning just (columns, lines). After that change, the app was rechecked: still `34 60`.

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
