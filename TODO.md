# TODO

Work that's planned but not built yet. Newest decisions are in `AI_JOURNAL.md`.

---

## 1. Multiple shells next to an agent (planned, not started)

**Goal.** An agent can have any number of linked shells, for example a dev server, a test watcher and a scratch shell, instead of exactly one.

### Three ways to lay it out

| | **A. Stacked in the side column** ⭐ recommended | **B. Tabs inside the side pane** | **C. Drawer under the agent** |
|---|---|---|---|
| Looks like | The design's right-hand column split top to bottom, one header + pane per shell | One shell visible at a time, with a row of tabs `↳ api-dev │ web-dev │ +` above it | Shells side by side in a strip under the agent pane |
| See several at once | Yes | No | Yes |
| Shell size | Shorter as you add more (3 shells at 48 rows → 16/15/15) | Always the full column height | Full width, but short |
| Agent pane | Never changes size when shells are added | Never changes size | Gets shorter, so claude reflows on every add/remove |
| Fits the canvas | Closest: it's the existing side column, repeated | Close | Departs from the design |
| Work | Smallest | Medium (a tab row, plus click and key handling) | Medium, and touches the agent's size logic |

**Why A:** it extends the design you already have, you can watch every shell at once, and the agent's pane, so claude, never reflows.

**Open choice for A:** what to do when there are too many shells for the height (each slice under about 4 rows). Option 1: show the first few and a "+2 more" row that opens the rest. Option 2: switch that agent's column to tabs (B) past a threshold.

### Build path (option A)
- [ ] `src/workspace.rs`: drop the "one terminal per agent" rule.
  - Replace `linked_terminal(agent)` with `linked_terminals(agent) -> Vec<&Terminal>`, in creation order.
  - `link()` moves a terminal to the agent without unlinking its other shells.
  - Unit tests: several shells per agent; linking moves a shell between agents.
- [ ] `src/ui/layout.rs`: `pane_areas(body, side_panes: usize)` returns the side column as an equal-height stack of header + pane slices, with any remainder going to the top slices.
  - Tests: 1 and 3 slices; the agent pane doesn't depend on the count; tiny screens don't underflow.
- [ ] `src/app.rs`:
  - `PaneFocus::Side` becomes `PaneFocus::Linked(terminal id)`.
  - ⌃⇧T cycles agent → shell 1 → shell 2 → … → agent.
  - Opening a linked shell from the overview focuses that shell.
  - Unlinking or closing the focused shell returns focus to the agent.
  - `pane_size_for` uses the shell's slot in the stack, and all shells resize when one is added or removed.
- [ ] `src/ui/panes.rs`: draw every linked shell with its own header (restart, unlink, ×). The divider is bright when any shell has focus, and the focused shell's header is highlighted.
- [ ] `src/ui/bars.rs`: the ⌃⇧T hint reads "next pane". The agent header always offers "+ link terminal", even when it already has shells.
- [ ] `src/ui/overview.rs`: an agent row lists all its shells (`↳ api-dev ● · web-dev ✕`). The milestone 5 tile footer does the same.
- [ ] Prompts: "link to ‹agent›" in new-terminal *adds* a shell. The link prompt lists the terminals not already linked to this agent.
- [ ] **Verify end to end** (test tmux at 160×48):
  - three linked shells get heights 16/15/15;
  - ⌃⇧T visits each one;
  - unlinking the middle shell resizes the other two;
  - claude's width stays the same throughout.

---

## 2. Milestone 3: persistence and resume
- [ ] Save agents, terminals, links and the last view to `~/.config/dispatcher/state.json` after every change (temp file + rename). No secrets.
- [ ] Start claude with `--session-id <uuid>`. Store `claude_session_id` and `has_conversation`. Follow the `session_id` in hook payloads after `/clear` or `/resume`.
- [ ] Relaunch:
  - agents use `claude --resume <id>`, or the same `--session-id` when there was no conversation yet (`--resume` fails on an empty ID);
  - plain shells start fresh;
  - terminals with a command come back **stopped**, with restart one key away.
- [ ] A corrupt state file stops startup with its path and the parse error. Never overwrite it silently.

## 3. Milestone 5: overview tiles
- [ ] Replace the agent list with the canvas's tile grid (3×2 at the design size, reflowing with the number of agents).
- [ ] Tile body: a live crop of the bottom of that agent's real screen.
- [ ] Tile header: glyph, name, "claude", time in status. It fills with the alert color when the agent needs input.
- [ ] Tile footer: linked shell(s), or "+ link". Clicking a tile opens it; the selected tile gets a bright outline.
- [ ] TERMINALS strip: listening ports (":3000") by polling `lsof -nP -iTCP -sTCP:LISTEN` and `ps` every 3s and matching each terminal's process tree, plus uptime.

## 4. Milestone 6: polish
- [ ] OSC 52: copying from claude or vim reaches the system clipboard (re-send it to iTerm2).
- [ ] Forward mouse clicks, drags and wheel to programs that turned on mouse reporting, with coordinates relative to the pane.
- [ ] Focus events: send `CSI I` / `CSI O` when switching panes, to programs that asked for them.
- [ ] Bell marks a session as needing attention.
- [ ] `?` help screen listing the keys.

---

## Decisions waiting on you
- [ ] **Alert banner placement.** It currently replaces the key-hint bar. The canvas gives it its own row, but that would resize every PTY whenever an alert comes or goes. Keep it, or switch?
- [ ] **Shortcuts: plain Ctrl or Ctrl+Shift** (parked). With plain Ctrl, programs inside lose these keys:
  - Ctrl+W: delete-word in zsh and claude;
  - Ctrl+G: claude's open-in-editor;
  - Ctrl+T: claude's todo list, zsh's transpose;
  - Ctrl+N: zsh's next-history;
  - Ctrl+B: zsh's back-one-character.

  Middle ground: plain Ctrl for G, N, T and B, keep Ctrl+Shift+W for close.

## Known limits (not scheduled)
- Selecting text with the mouse needs Option-drag, because dispatcher captures the mouse.
- "Needs input" after a reply is a heuristic: the reply's last line ends with `?`.
- Every new folder shows claude's "trust this folder?" dialog once, before status hooks run there.

## Optional, for you
- [ ] Add `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` to your shell profile to run `cargo` yourself.
- [ ] `git init` and a first commit. `.gitignore` already excludes `/target`.
