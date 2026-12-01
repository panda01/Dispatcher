# AI Journal

What was built in dispatcher, why, and with which tools. Newest entries first.

---

## 2026-12-01 11:25 EST: Projects: two more code-review fixes

**Request.** Your review stop hook ran `/code-review` after the lock change. It reported 2 important findings and 5 nits. The important ones are fixed and verified here; the nits are listed in `TODO.md`.

**1. A click on a PROJECTS row could act on a different folder** (`App::replace_project_listings`).
- **Cause.** Click targets name a folder by its row number, from the last frame drawn. If git's listing arrived in the same batch as the click, the rows had already changed under it. At startup, for example, the worktrees appear a few ms after the roots.
- **Fix.** Replacing the listings drops the folder click targets, including the key bar's `x remove worktree`. A click in that short gap does nothing, and the next frame draws fresh targets.

**2. After a worktree was removed, the selection fell onto the next row.**
- **Cause.** When the selected folder was gone, the index stayed where it was, so it could land on a terminal. A second `x` would close it, without asking if its process had ended.
- **Fix.** The selection moves to that project's main checkout.

**Verified end to end** (test tmux `-L dtest`, release build; `~/.dispatcher` removed afterwards):
- With `↳ feat` selected above a `zsh` terminal, `x` then `y` left the selection on the clone's root row, not on `zsh`.
- An SGR mouse click on the `↳ feat3` row, sent with `send-keys -l`, started claude in that worktree, so clicks still work after the redraw.
- The same-batch race can't be timed by hand; a unit test covers it.

**Tests** (145): the selection goes to the main checkout when its worktree goes; folder click targets are dropped when the rows change. Both fail on the old code.

---

## 2026-12-01 11:15 EST: Projects: a lock so two dispatchers don't lose each other's projects

**Request.** You asked what in `projects.json` could be overwritten, then: "we should lock the file".

**Problem.** Each dispatcher read `projects.json` once at startup and wrote its whole list back when it recorded a new repo. With two windows open, the second save dropped the first one's new entry. Both also wrote through the same `projects.json.tmp`, so two saves at once could leave a broken file, and dispatcher would then refuse to start.

**Change** (`ProjectStore::add` in `src/projects.rs`).
- A save now holds an exclusive lock on `~/.dispatcher/projects.json.lock` (`File::lock`, which is flock). It waits if another dispatcher is saving; a save is a small read and write.
- Under the lock it reads the file again, adds the new repo to what's there, and writes it back (temp file + rename, as before). This dispatcher's list becomes the file's, so it also picks up repos the other one added.
- **Why a separate lock file:** saving renames a new `projects.json` into place, so a lock held on the old file wouldn't be seen by the next process that opens the new one.
- `read_roots` and `write_roots` are now shared by load and save.
- The format is unchanged.

**Verified end to end.** Two release dispatchers in test tmux sessions (`-L dtest`), each in a different clone, both started with no `projects.json`:
- the second recorded `clone2`, then the first recorded `clone`;
- the file held both;
- the first dispatcher's PROJECTS showed both.

`~/.dispatcher` was removed afterwards. While testing, tmux read the bare target `-t d` as matching `d2`, so exact targets (`-t =d:`) are needed when sessions share a prefix.

**Tests** (143):
- two stores loaded before either saves keep both projects;
- 16 threads saving at once lose nothing. Without the lock it failed on every run; with it, it passed 5 runs out of 5.

---

## 2026-11-30 18:20 EST: Projects: two code-review fixes

**Request.** Your review stop hook ran `/code-review` on the projects change. It reported 2 important findings and 7 nits. The important ones are fixed and verified here; the nits are listed in `TODO.md`.

**1. The overview selection could move to a different row** (`App::replace_project_listings` in `src/app.rs`).
- **Cause.** The selection is a row number. Folder rows sit between agents and terminals, and a background listing can add or drop them. Every row after them then shifted, so `x` could act on a different terminal or folder.
- **Fix.** Before new listings replace the old ones, the selected agent, terminal or folder path is noted, then selected again by lookup (`select_overview_entry`, also used by `select_in_overview`).

**2. A worktree being deleted could be reopened or removed again.**
- **Cause.** Nothing tracked a running `git worktree remove`.
- **Fix.** `removing_worktrees` holds those folders until `WorktreeRemoved` arrives. Reopen and remove are refused with "worktree web is still being removed", and the row shows `removing…`.

**Verified end to end** (same rig; a worktree with 90,000 committed files, so git took about 5 s to delete it):
- After `x` `y`, the row showed `removing…`, and Enter on it gave the notice and started nothing.
- Down moved the selection to the `zsh` terminal, and it stayed there when the row went away. Removing a row is a case the old clamp also happened to get right; the unit test covers adding one.
- `git branch` still listed `web`.

**Tests** (141): the selection stays on a terminal when a folder row is added before it, and on a folder when another goes; a worktree being removed can't be reopened or removed again. Both fail on the old code.

---

## 2026-11-30 17:55 EST: Projects: remembered repos and their worktrees

**Request.** "I want to introduce the concept of projects to this. We can save a config in a json file, but essentially each root git repo that has been opened would be a project, and any worktrees in it would be an indented list that can be reopened, or removed."

**Your choices, from the plan review:**
- a PROJECTS section in the overview, between the agents and the TERMINALS strip, in the same ↑↓ selection;
- reopening starts a fresh claude, or shows the agent already there;
- removing deletes the folder and keeps the branch, with no `--force`;
- every worktree of the repo with a branch is listed;
- the file lives at `~/.dispatcher/projects.json` (moved there from `~/.config/dispatcher` in review).

**What was built:**
- **The list** (`src/projects.rs`, new). `ProjectStore` keeps the repos' main checkouts, in the order first opened.
  - Only roots are saved; worktrees are always read from git, so the list can't drift from disk.
  - It's saved with a temp file and a rename.
  - A file that won't parse stops startup with its path and the parse error. It's loaded before the UI takes over the terminal, and it's never overwritten.
  - The `serde` derive was added; serde was already a dependency of serde_json.
- **Recording.** `App::create_agent` adds the repo's main checkout whenever the new-agent form found one. Folders outside git and bare-main repos are skipped.
- **Listing without waiting.**
  - Roots show at once, and `refresh_projects` lists their worktrees on a thread (`AppEvent::ProjectsListed`). A refresh counter drops late, older results.
  - It runs at startup, after a project is added, after a worktree is created, and after one is removed.
  - Relaunch: first frame in 2-5 ms, listing about 10-17 ms later.
- **Selection** (`OverviewEntry`). The overview's rows are now agents, then project folders, then terminals. `selected_overview_item` still returns only agents and terminals, so existing callers are unchanged.
- **Reopen** (`Command::ReopenFolder`, Enter or a click).
  - If an agent's cwd is in that folder, it shows that agent. The deepest folder wins, since `.dispatcher/worktrees/*` sit inside the root.
  - Otherwise it starts claude there, named after the branch (or the folder, for a root).
- **Remove** (`Command::RemoveWorktree`, `x`).
  - Refused for a main checkout, and while an agent or terminal works in the folder ("close api first").
  - Otherwise it asks first, then runs `git worktree remove` on a thread (`worktree::remove_worktree_in_background`).
  - Git's refusal is shown with the long path replaced by the folder's name, because the first run cut the reason off the bar.
- **Drawing** (`src/ui/overview.rs`).
  - A root row shows its path, its branch and the agents in it.
  - A worktree row shows `↳ branch`, its path (relative to the root when inside it, so the agent markers fit; the first run pushed them off screen), and its agents.
  - The key bar on a folder shows `enter reopen`, plus `x remove worktree` on worktrees.

**Verified end to end** (test tmux `-L dtest`, 160×48, release build, a scratch clone with an origin; `~/.dispatcher` didn't exist before and was removed afterwards):

| Check | Result |
|---|---|
| Agent in the clone | PROJECTS showed the root, `master` and `○ clone`; `projects.json` held the root |
| Agent named `api` | `↳ api  .dispatcher/worktrees/api  ○ api` appeared once the worktree was made |
| Quit and relaunch | Project and worktree came back; first frame in 5 ms |
| Enter on `↳ api` with no agent | Fresh claude in the worktree; Enter on the root started one there too |
| Enter on `↳ api` with its agent running | Jumped to it; still one `claude --name api` process |
| `x` while its agent ran | "close api first: it's working in this worktree" |
| Agent closed, `x`, `y` | Folder gone, `git branch` still lists `api`, row gone |
| Untracked file in `web`, `x`, `y` | "couldn't remove worktree web: fatal: 'web' contains modified or untracked files, use --force to delete it"; folder kept |
| Garbage in `projects.json` | Exit 1: "…/projects.json isn't valid projects JSON: expected value at line 1 column 15"; file unchanged |

**Tests** (139, up from 128):
- the store: missing file, corrupt file, saved once each, in order;
- a gone folder;
- folder order and deepest match;
- `remove_worktree` keeps the branch, and refuses a dirty worktree;
- overview order;
- reopen jumps to the existing agent;
- removal refused in use or for a root;
- removal asks first.

---

## 2026-11-30 09:47 EST: New agents start in the launch folder

**Request.** "when we go to make a new agent it should always be at the root folder we started the dispatcher in, not the folder we last opened."

**Change** (`App::open_new_agent_prompt` in `src/app.rs`).
- **Before:** the folder field was pre-filled with the cwd of the agent selected in the overview, which since worktrees is often `.dispatcher/worktrees/<name>`.
- **Now:** it is always `launch_dir`, the folder dispatcher was started in. That folder is already the base for Tab completion and for relative paths.
- **Unchanged:** the new-terminal prompt still starts in the current agent's folder (`default_directory`, now documented as the terminal default), so a shell opened next to an agent lands in its folder or worktree.

**Verified end to end** (test tmux `-L dtest`, release build, launched from a scratch folder):
- with an agent in `~/Projects/dispatcher` selected, `n` showed the scratch folder;
- clicking `⌃⇧B + terminal` in that agent's view still showed `~/Projects/dispatcher`.

**Test:** `new_agents_start_in_the_launch_folder_not_the_selected_agents` (128 tests). It fails when the old default is put back.

---

## 2026-11-30 09:28 EST: Click-drag copy: eight code-review fixes

**Request.** Your review stop hook ran `/code-review` on the click-drag change. It reported 8 important findings and 4 nits. The important ones are fixed and verified here; the nits are listed in `TODO.md`.

**1 and 3. Copies could land out of order, and a flood started unlimited pbcopy processes** (`src/clipboard.rs`).
- **Cause.** Each copy had its own thread and pbcopy. A double-click then a triple-click could finish in either order. A program sending OSC 52 in a loop started one process per copy.
- **Fix.** `Clipboard` is now one long-lived thread, started in `main` next to the others. It runs pbcopy for one copy at a time, in order. When several copies are waiting it runs only the newest, since the others would be replaced at once. The success log line (length only) moved there, so it is written once per pbcopy run.

**2 and 6. New output mid-drag moved the selection; a key mid-drag could leave a highlight nothing cleared** (`src/mouse_selection.rs`).
- **Cause.** `HeldSelection` kept the press point from the moment of the press. Output that scrolled the screen made that point stale, and rebuilding from it selected the wrong lines. The rebuild also brought back a selection that a key had cleared, without marking the pane as highlighted.
- **Fix.** The selection is created at the press. An empty character selection selects nothing. Each drag now does alacritty's `update` then `include_all`, so both end cells are included from the press end alacritty keeps current. Nothing is stored, and nothing is rebuilt: a cleared selection stays cleared.

**4. A release after the view changed was dropped** (`src/app.rs`).
- **Fix.** `MouseGrab` keeps the last cell the mouse reached. If the pane is no longer drawn (Ctrl+G with the button down, say), the release still goes to it at that cell.

**5. A crashed program's last screen couldn't be selected.**
- **Fix.** Presses go to the program only while it runs (`mouse_goes_to_program`). Otherwise dispatcher selects, so a crash message can be copied.

**7. UTF-8 mouse mode (1005) sent invalid bytes** (`src/input_encoding.rs`).
- **Fix.** Coordinates from 95 up are now one UTF-8 character of up to two bytes, up to cell 2015, as in alacritty and xterm. The button stays one byte.

**8. Two buttons at once confused the program.**
- **Fix.** Drags and releases carry their own event's button. A program's grab now lasts past a release, so the second button's release reaches it too, until the next press.

**Verified end to end** (same rig as the entry below: test tmux `-L dtest`, 160×48, clean env, release build; your clipboard's text saved and restored):

| Fix | Check | Result |
|---|---|---|
| 1, 3 | A shell loop sent 300 OSC 52 copies | At most 1 pbcopy at a time; 112 runs; the clipboard ended on `copy 300`. |
| 2 | Press on a line printing `49`, hold while 3 `tick` lines scroll it up, then drag | Copied `49` to `52`: the press end stayed on its text. |
| 4 | Press and drag in a mouse-mode shell, Ctrl+G, release over the overview | `cat -v` showed the release `ESC[<0;15;2m` at the last cell. |
| 5 | `kill -9` a shell after it turned mouse mode on and printed `some error text` | Dragging over its last screen highlighted and copied `some error text`. |
| 6 | A key in the middle of a drag | The highlight went away and didn't come back; nothing was copied. |
| 7 | Mode 1005, click at column 100 | Raw bytes `1b 5b 4d 20 c2 84 22`, release `… 23 c2 84 22`. |
| 8 | Left down, right down, left up, right up | `<0;…M <2;…M <0;…m <2;…m`. |
| Regression | Forward, backward and crossing drags, two rows, double- and triple-click | The same results as the entry below. A real claude fullscreen drag still copied through OSC 52 ("from session 3 (OSC 52)"). |

**Tests** (127, up from 124): output arriving mid-drag; a selection cleared mid-drag stays cleared; UTF-8 mode, including its last reachable cell.

---

## 2026-11-30 09:13 EST: Click-drag copies text, as in tmux

**Request.** "how can we make it so i can click drag highlight portions of the text and it is automatically copied to the keyboard like with tmux?" Until now dispatcher captured the mouse, so text could only be selected with iTerm2's Option-drag.

**Your choices, from the plan review:**
- claude panes get the mouse, as tmux does;
- dispatcher's highlight stays after release, until the next click, key or paste;
- double-click selects a word and triple-click selects a line.

**How each press is routed** (`App::mouse_down` in `src/app.rs`, tmux's rule).
- **The pane's program asked for the mouse:** it gets the press, the drag and the release, and does its own selecting. That covers claude in `"tui": "fullscreen"`, vim with `mouse=a` and htop (`program_wants_the_mouse`, shared with the wheel).
- **Every other pane** (shells, less): dispatcher selects.
- **The grab:** a press grabs its pane until the release, so the drag and the release go there even after the pointer leaves it. Coordinates stay clamped to the pane's edge (`PaneRegion::cell_at`).
- **Focus:** a press on a pane also focuses it. In the agent view the panes are themselves click targets (Focus), so that target runs, and then the press goes on to the pane. The first end-to-end run caught this: the Focus target swallowed every press, so claude never saw a drag.

**Forwarding** (`encode_mouse_report` in `src/input_encoding.rs`).
- The wheel encoder became one encoder for press, drag (`+32`) and release. SGR uses `m` for a release; legacy reports send button 3. The wheel now calls it too, and its existing tests are unchanged.
- Drags only go to programs that turned on drag or motion tracking (1002/1003). A click-only program (1000) gets the press and the release.

**Dispatcher's selection** (new `src/mouse_selection.rs`).
- **Built on alacritty_terminal's own selection** (`Term::selection`, `selection_to_string`). alacritty keeps it on its text while output scrolls, drops it when that text is overwritten, joins soft-wrapped lines, and keeps wide characters whole.
- **`ClickCounter`:** presses within 500 ms on the same cell go character → word → line, and a fourth starts over.
- **`HeldSelection::drag`** always includes both end cells, dragging either way. It rebuilds the selection only when a drag crosses back over the press point. Otherwise it calls `update`, so the press end stays where alacritty moved it as output scrolled.
- **Drawing:** a selected cell is drawn with reverse video toggled (`src/terminal_view.rs`). A cell the program had already reversed shows normal, as in iTerm2.

**One clipboard path** (new `src/clipboard.rs`).
- **How it copies:** `/usr/bin/pbcopy`, on its own thread, with `LC_ALL=en_US.UTF-8`. pbcopy decodes its input with the locale, and `LC_ALL` overrides `LANG`.
- **Failure:** shown as "couldn't copy: …" in the bottom bar, and logged.
- **Why not OSC 52 to iTerm2:** iTerm2 ignores OSC 52 without a word unless "Applications in terminal may access clipboard" is on, and it's off by default.
- **OSC 52 from programs:** a program's OSC 52 copy (`Event::ClipboardStore`) now becomes `AppEvent::CopyToClipboard` and takes the same path. That's how claude's fullscreen copy reaches macOS inside dispatcher. The log records only the length, never the text.
- **Programs can't read the clipboard:** OSC 52 reads (`ClipboardLoad`) stay ignored on purpose.

**Diagnostics.** `DISPATCHER_LOG_KEYS=1` now also logs each mouse event and which side a press went to.

**Verified end to end first.** Rig: test tmux `-L dtest`, 160×48, clean env, release build. Mouse input went in as the SGR sequences iTerm2 sends. The highlight was read from `tmux capture-pane -e`, and the clipboard from `pbpaste`. Your clipboard's text was saved first and restored afterwards.

| Pane | Check | Result |
|---|---|---|
| Shell | Forward drag, then backward drag over `alpha beta gamma` | Both copied `beta gamma`, both end cells included. Reverse video on exactly those cells, still there after release. |
| Shell | A drag that crosses back over its press point | `ha beta`: the selection flipped around the press cell. |
| Shell | Two rows; a 200-character line wrapped at 160 | `beta gamma\ncafé`; one 200-character line with no newline. |
| Shell | `café ✓ end` | Correct UTF-8 bytes on the clipboard. |
| Shell | Double-click, triple-click, 4th click on `gamma` | `gamma`; the whole line; the highlight cleared and nothing copied. |
| Shell | A drag past the pane's top edge; selecting while 15 lines scrolled back | Clamped (`pha b`); copied the old lines `242\n243`. |
| Shell | A key, a click elsewhere, a paste | Each cleared the highlight, and the key and paste still reached zsh. |
| Shell | `printf '\e]52;c;…'` | The clipboard had `hello from osc52 ✓`. |
| Shell, `cat -v` with mouse mode on | Press, two drags, release | `ESC[<0;12;2M ESC[<32;18;2M ESC[<32;31;2M ESC[<0;31;2m`, relative to the pane. In mode 1000 the drags were left out. |
| Real claude 2.1.332, fullscreen, nothing submitted | Drag over a line of its output | Claude's own blue selection appeared, and its OSC 52 copy reached the clipboard ("session 1 put 25 characters on the clipboard (OSC 52)"). |
| Agent view with a linked shell | A click on claude, then a drag in the shell | The click moved focus to claude (typed text landed in its prompt). The drag copied `beta gamma` with dispatcher's highlight and focused the shell. |
| Timing | Typing after all of the above | No `slow second:` lines. |

**Not driven end to end:** a pbcopy failure. It's called by absolute path, so it couldn't be broken without changing the code. The error path is the same notice-plus-log pattern used elsewhere.

**Tests** (124, up from 110): the encoder's SGR and legacy press/drag/release; the routing rule; `ClickCounter`; drags forward, backward and crossing, multi-row, wrapped, word, line, scrolled back and clamped; reverse video toggling; `cell_at` clamping; OSC 52 store forwarded and load dropped. Breaking the backward-drag sides or the reverse toggle on purpose made the tests fail.

**Tools:** Rust (alacritty_terminal's selection, std `Command`), pbcopy, tmux, `strings` on the claude binary (read-only) to find its `copyOnSelect` (on by default) and copy methods.

---

## 2026-11-29 19:31 EST: Worktree agents: four code-review fixes

**Request.** Your review stop hook ran `/code-review` on the worktree change. It reported 4 important findings and 7 nits. The important ones are fixed and verified here; the nits are listed in `TODO.md`.

**1. A git failure blocked the folder** (`src/prompt.rs`, `src/ui/bars.rs`).
- **Cause.** Any error from `git worktree list` other than "not a git repository" (git missing, "dubious ownership", a broken `.git`) kept the prompt on the folder step, so not even a plain agent could start there.
- **Fix.** The name step now opens with `repo: None` and a `git_problem`. The bar shows `✕ git failed, name only: <git's message>` in the error color, and the problem is logged. It's still loud, but it no longer blocks.

**2. Some clones had no `origin/<default>` to start from** (`src/worktree.rs`).
- **Cause, single-branch clones.** In a single-branch clone, `git fetch origin master` only writes `FETCH_HEAD`, so `git worktree add … origin/master` failed with "invalid reference".
- **Fix.** The fetch now names its destination: `+refs/heads/<b>:refs/remotes/origin/<b>`.
- **Cause, bare main worktree.** When the repo's main worktree is bare, `main` was the bare git folder, so `.dispatcher/` would have landed inside it.
- **Fix.** `RepoWorktrees::main` is now an `Option`, and `main_checkout()` refuses with "this repo's main worktree is bare, so there's no checkout to put .dispatcher/ in".

**3. A bad branch name failed only after the agent was added** (`src/worktree.rs`, `src/app.rs`).
- **Fix.** The new `check_new_branch` runs `check-ref-format` before the agent is added. It's local and takes a few ms. A name like `fix login` now keeps the prompt open with "'fix login' can't be a branch name".

**4. Existing branches were offered as new ones** (`src/worktree.rs`, `src/prompt.rs`, `src/app.rs`).
- **The folder's own branch** (e.g. `master` in the main checkout) is now a plain label: the agent works in the folder, which is already on it. `RepoWorktrees::own_branch` comes from the same `git worktree list`.
- **A local branch with no worktree** is refused before anything starts, via `rev-parse --verify refs/heads/<b>` in `check_new_branch`: "branch 'X' already exists but has no worktree; pick another name". This keeps the plan's "refuse an existing branch", only earlier. Checking that branch out into a worktree would be the other option.
- **A branch still being set up** for the same repo is refused: "a worktree for branch 'X' is still being created". `WorktreeSetup::Creating` now records the repo's main checkout for this.

**Verified end to end** (same rig as the entry below; `setup_rig.sh` gained the extra repos below).

| Repo | Check | Result |
|---|---|---|
| `broken`, a folder with a garbage `.git` | Enter on the folder | The name step opens with `✕ git failed, name only: … invalid gitfile format …`, and `api` starts as a plain agent there. |
| `demo-single`, a `--single-branch -b dev` clone without `origin/master` | New worktree `api` | Created, at the seed's `master`. |
| `bare-wt`, a worktree of the bare `bare.git` | A new name | The prompt stays open with the bare-repo message, and no agent is added. |
| `demo` | `fix login`, then `lonely` (a branch with no worktree) | The prompt stays open with each reason, and no agent is added. |
| `demo` | `master` | A plain agent in `demo`. |
| `demo` | A second `dup` while the first (fetch slowed to 5 s) is still being set up | Refused with "still being created", and the first `dup` finishes. |

**Tests** (110, up from 106):
- the single-branch clone (it fails with "invalid reference: origin/master" when the old fetch is put back);
- a bare main worktree;
- a git failure that is an error, not "outside git";
- a broken `.git` that still reaches the name step, with its reason;
- the folder's own branch as a label;
- `check_new_branch` refusing a bad name and an existing branch.

---

## 2026-11-29 19:17 EST: A different agent name puts the agent in a git worktree

**Request.** "After you choose a folder the name should be a worktree if it is different from the folder name", and the worktree should be real for both git and claude. Four plan reviews then settled the rest:
- nothing is pushed: the branch stays local;
- Tab in the name field goes through the repo's existing worktrees, and picking one reuses it;
- the worktrees live in `<repo>/.dispatcher/worktrees/<name>`, and git ignores that folder automatically.

**What the name means now** (`NewAgentForm::name_effect` in `src/prompt.rs`, used by both the prompt hint and `App::create_agent`):
1. **Empty, or the folder's own name:** a plain agent in the folder, as before.
2. **The branch of one of the repo's other worktrees:** the agent opens in that worktree at once. The hint says `⎇ existing worktree`.
3. **Any other name in a git repo:** a new worktree on a new branch of exactly that name. The hint says `⎇ new worktree + branch <name>`.
4. **Any other name outside git:** just the label. The hint says `not a git repo: name only`.

The agent keeps the subfolder you picked inside the worktree, when that subfolder exists there.

**How a new worktree is made** (new `src/worktree.rs`).
- The agent appears at once with `○ SETTING UP`, and the work runs on a background thread, because the fetch can take seconds. When it's done, `AppEvent::WorktreeReady` moves the agent's cwd to the worktree and starts claude there.
- The steps:
  1. `check-ref-format`, so a bad name gets a clear message.
  2. Find origin's default branch: `origin/HEAD`, or `ls-remote --symref` when that ref is unset, as in repos that weren't cloned.
  3. `git fetch origin <default>`.
  4. Write `.dispatcher/.gitignore`.
  5. `git worktree add --no-track -b <name> <main>/.dispatcher/worktrees/<name> origin/<default>`.
- A failure shows git's own message in the agent's pane (`✕ WORKTREE FAILED`) and goes to the log.
- Closing the agent keeps its worktree and branch. If the agent is closed before its worktree is ready, claude never starts.

**Why these choices.**
- **Not `claude --worktree`.** Its branch would be named `worktree-<name>`. It asks "keep or remove?" when a named session ends, which would get in the way of close and quit. And dispatcher couldn't know the path in advance.
- **`.dispatcher/worktrees/`, not `.claude/worktrees/`.** Claude Code's docs say its automatic cleanup leaves "a worktree created with `git worktree add` outside `.claude/worktrees/`" in place. Inside that folder it wasn't clear which worktrees the cleanup could delete. This also made a `git worktree lock` unnecessary (it was considered in the v4 plan, then dropped).
- **A `.gitignore` of `*` inside `.dispatcher/`.** It ignores the whole folder, itself included, in every clone, with no edit to the tracked `.gitignore` and nothing to commit. Ruff and pytest use the same trick for their caches. Without it, the main checkout would show the folder as untracked, and `git add -A` there would add each worktree as an embedded repo. An existing file there is left alone.
- **Git is kept off the terminal.** Every git call (`run_git`) runs with stdin closed, `GIT_TERMINAL_PROMPT=0` and `LC_ALL=C`, in its own session (`setsid` in `pre_exec`). Otherwise an ssh passphrase or host-key prompt could open dispatcher's tty, eat keys and draw over the UI.
- **Shared Tab code.** The folder field's Tab code became one routine, `complete` in `src/prompt.rs`, which both steps use. `FolderMatches`/`FolderCompletion` became `Matches`/`Completion`, and `write_folder_matches` became `write_matches`.

**Verified end to end first.**
- **Rig:** test tmux `-L dtest`, 160×48 (330 wide for the prompt checks, because of the long scratchpad path), clean env, release build.
- **Repos:** all throwaways in the session scratchpad, built by `scripts/setup_rig.sh` there:
  - `seed`, a repo with one commit;
  - `remote.git`, a bare clone of `seed`, acting as origin;
  - `demo`, cloned from it, plus a sibling worktree on `feature-x` and a detached one;
  - `demo-noheads`, with `origin/HEAD` deleted;
  - `plain`, a folder outside git.
- **Nothing ran against this repo or GitHub.**

| Check | Result |
|---|---|
| `demo` → name `api` | `⎇ new worktree + branch api` → `SETTING UP` → claude in `.dispatcher/worktrees/api`. The branch starts at `origin/master` with no upstream, and the origin has no `api` branch. `.dispatcher/.gitignore` holds `*`. The main checkout's `git status --porcelain` and `git add -A --dry-run` are empty. |
| claude and a linked terminal | A tiny claude turn printed the worktree path and `api`. A linked command terminal defaulted to the worktree and printed `api`. |
| Tab on an empty name in `demo` | Lists `api  feature-x`, not the detached worktree or `demo` itself. Tab and Shift+Tab cycle them. `f` then Tab gives `feature-x` and `⎇ existing worktree`. Enter opens the agent there in under 0.1 s, with no new worktree. |
| `api` typed while `api` is open | Opens the same worktree as `api-2`. Closing both and creating `api` again reuses it. |
| From `demo-feature` itself | Tab offers `api  master`. |
| The folder's name, or an empty name | Plain agents `demo` and `demo-2`, with no worktree or branch. |
| `plain` | Tab does nothing. A different name shows `not a git repo: name only` and gives a plain agent. |
| `demo-noheads` | `ls-remote` found `master`. A hand-edited `.dispatcher/.gitignore` was kept, and `origin/HEAD` is still unset. |
| Failures | Each shows its message in the pane: `fix login` → "can't be a branch name"; origin at a missing path → git's fetch error; an existing branch `lonely` → "a branch named 'lonely' already exists". |
| Closed while setting up (fetch slowed to 8 s via `remote.origin.uploadpack`) | No confirmation. The worktree finished, claude never started, and the log says so. |
| A fake `core.sshCommand` that writes a prompt to `/dev/tty` and reads from it | It got "Device not configured", nothing reached the screen, and the fetch failed at once with git's message. |
| Timing, key to screen | Folder Enter → name step 22–37 ms (`git worktree list` is 8–15 ms of that). Name Enter → agent view 17–23 ms. Worktree ready 68–95 ms with a local origin. |

- **Found and fixed during e2e:** the agent's cwd ended in `/` (`…/api/`), because joining an empty subfolder adds one. Its test compares the text, since `Path` equality ignores a trailing `/`; it fails without the fix.
- **Tokens:** one tiny claude turn, plus one turn your review-before-stop hook started in that test agent. Claude ended it without doing a review.

**Tests** (106, up from 93):
- `src/worktree.rs`, on temp repos with a local bare origin and commits that skip your identity, signing and hooks:
  - a new branch from `origin/master` with no upstream, and nothing pushed;
  - the self-ignoring folder, and an edited `.gitignore` that is kept;
  - the `ls-remote` fallback;
  - no origin;
  - a bad name and an existing branch;
  - a folder outside git;
  - parsing `git worktree list --porcelain` (bare, detached, locked and missing entries, nested worktrees, the subfolder);
  - the agent's starting folder.
- `src/prompt.rs`:
  - Tab in the name fills a single match, fills the shared prefix and cycles, and lists everything on an empty name;
  - Tab does nothing outside git;
  - `name_effect` for each case.

**Tools:** Rust (std `Command`, `libc::setsid`), git, tmux, and a claude-code-guide agent that read the Claude Code docs on worktrees and their cleanup.

---

## 2026-11-29 13:24 EST: Whole-repo code review: six fixes for wrong statuses, crashes and orphaned processes

**Request.** "Can we do a code-review on the whole repo?" `/code-review` reported 15 findings, 4 of them important. Your review stop hook says to fix the important ones, verify them, and list the rest. In the plan review you also asked for two more to be fixed: closing an agent then quitting at once, and SIGHUP/SIGTERM. Both can leave claude running with no dispatcher.

**1. A parallel tool's report could hide a permission prompt** (`src/agent_status.rs`, comments in `src/claude_hooks.rs` and `src/app_event.rs`).
- **Cause.** Every hook is its own `dispatcher hook` process, so two hooks claude starts a few ms apart can connect in either order. When a tool running in parallel finished, its PostToolUse report could be stamped after another call's PermissionRequest. Every tool report meant "working", so the agent showed ◐ WORKING while claude was blocked. This also covers the related finding that any tool's progress cleared the prompt.
- **Checked first** with `DISPATCHER_LOG_HOOKS=1` on a real permission prompt. PermissionRequest carries no `tool_use_id`, but its `tool_name` and `tool_input` match the PostToolUse of the same call exactly.
- **Fix.** `HookEvent::ToolUse` is split into `ToolStarted` (PreToolUse) and `ToolFinished { call }` (PostToolUse). `PermissionRequest` carries its `call` too. While a prompt is open, a *different* call finishing is ignored; only the prompted call's own end clears it.
- **A tool starting still clears it.** This differs from the plan, which would have ignored every other call's report. A real "No, with feedback" decline showed claude moving straight on to another tool (PreToolUse for ToolSearch). Ignoring that would have left ▲ NEEDS INPUT on an agent that was working.

**2. A refused thread start killed the hook listener** (`src/claude_hooks.rs`).
- **Cause.** `std::thread::spawn` per connection panics if the system refuses a thread. That killed the listener for good, and the panic hook restored your terminal while dispatcher kept running.
- **Fix.** `thread::Builder` is used now. If the start fails, the report is read on the listener thread, bounded by the 2 s read timeout, so it isn't lost. The listener thread's own start failing fails startup with a message.

**3. After Esc, a late hook report could bring back ◐ WORKING** (`src/agent_status.rs`, `src/app_event.rs`, `src/pty_events.rs`, `src/app.rs`).
- **Cause.** `apply_title` switched to Idle without moving the status's stamp.
- **Fix.** `AppEvent::Title` now carries the instant the PTY thread read the title, and `apply_title` makes it the stamp. A prompt sent after Esc still applies. That is why the stamp comes from the PTY thread rather than the main loop.

**4. After a crash, a UI frame could land on your shell** (`src/host_terminal.rs`, `src/main.rs`).
- **Fix.** Frames go through `HostOutput`. It holds stdout's lock while it checks a closed flag that `restore()` sets first, so a frame goes out whole before the restore or not at all.
- **Side effect (intended, fail fast).** A panic on a background thread used to leave dispatcher running invisibly with raw mode off. Now the refused write ends it through the normal shutdown, with "writing to the terminal failed: the terminal was restored after a crash".

**5. Closing or restarting a process, then quitting at once, could orphan it** (`src/pty_session.rs`, `src/app.rs`).
- **Cause.** A closed process was stopped (SIGHUP → SIGTERM → SIGKILL) on a detached thread that dies when dispatcher exits. Claude ignores SIGHUP.
- **Fix.** `App` keeps the handles of those stop threads (`stop_in_background`), and `shutdown` waits for them.

**6. SIGHUP (closing the iTerm2 tab) and SIGTERM skipped the shutdown** (`Cargo.toml`, `src/main.rs`, `src/app_event.rs`, `src/app.rs`).
- **Fix.** `signal-hook` was already in `Cargo.lock` through crossterm, so nothing new is downloaded. A signal thread turns SIGHUP and SIGTERM into `AppEvent::QuitSignal`, which quits without a confirmation through the normal shutdown. Children still get default signal actions, because caught signals reset on exec.

**Verified end to end, before and after,** in the test tmux (`tmux -L dtest`, 160×48, clean env, release builds of the unchanged code and the fixed code). Scripts are in the session scratchpad under `repro/`.

| Check | Unchanged code | Fixed |
|---|---|---|
| 1. `parallel_tools.sh`: PermissionRequest(Bash) then PostToolUse(Read), through the real `dispatcher hook` client | ◐ WORKING | ▲ NEEDS INPUT; the prompted call's PostToolUse → ◐; a new tool's PreToolUse → ◐ |
| 1. Real claude, manual mode, approve | | ▲ → ◐ → ✓ |
| 3. `esc_late_hook.sh`: a real claude turn (`ping` running), a report connects, Esc ×2 (vim mode), the report lands 1.5 s later | ○ IDLE → ◐ WORKING, stuck | stays ○ IDLE; the next prompt still goes ◐ → ✓ |
| 5. `close_then_quit.sh`: a terminal running `trap '' HUP; exec sleep 6061`, close (y), q at once | `sleep 6061` orphaned | gone; log: "waiting for closed processes to stop (1)" |
| 6. `signal_quit.sh` with SIGHUP, SIGTERM and `tmux kill-window`, with an idle claude agent and that terminal | dispatcher killed (exit 129), alternate screen left on, `sleep 6061` orphaned | ~0.6–0.8 s clean shutdown, exit 0, nothing left, screen and `stty` restored |
| 4. Throwaway copies with test-only panic keys and a 50 ms slow-host delay, a pane running `yes`, background-thread panic ×3 | kept running invisibly with `yes` alive; frame bytes on the shell in 1 of 3 | quit 3 of 3 with the message above, nothing drawn, `yes` stopped |

- **Restart-then-quit** didn't orphan in either build. The quit also stops the replacement process, which takes long enough for the old one to finish stopping. Both paths now go through the same code.
- **The main-thread panic race** (the finding's own scenario) wasn't reproducible in either build. The process exits within ms of the restore, and stdout's lock already ordered a frame that was mid-write.
- **The thread-start failure (2)** can't be forced safely on macOS. Normal hook traffic worked in every run above.
- **Tokens spent:** a few tiny claude turns ("mkdir …, reply ok", the `ping` turn, "reply with just: ok").

**Tests** (93, up from 86):
- a parallel tool finishing leaves the prompt open, and the prompted call's end clears it;
- a tool starting after a prompt means claude moved on;
- a report sent before an interrupt is outdated, and a new prompt still counts;
- `App::shutdown` waits for a closed process that ignores SIGHUP. It fails, and leaves the orphan, when the wait is taken out;
- a quit signal quits without asking;
- SIGTERM becomes `QuitSignal`;
- `HostOutput` refuses writes after a restore.

All CI steps are clean: fmt, clippy `-D warnings`, the release build, `cargo test` (five runs in a row) and `cargo audit`.

**Not fixed, listed in TODO.md:** the 8 minor findings (logging details, Tab spacing, a test helper, a timing-dependent test).

---

## 2026-11-29 11:51 EST: Hook order, part two: `dispatcher hook` connects before reading the report

**Request.** Your new review hook (a Stop hook in `~/.claude/settings.json`) ran `/code-review` on the work below. It found one serious problem, and the hook says to fix serious findings, check them, and list the rest.

**Problem.** The 10:49 fix stamps each hook report when dispatcher accepts its connection. But `dispatcher hook` read claude's whole report from stdin before connecting. A large report (a 2 MB tool result) therefore still connected, and got stamped, after a small one claude sent later. The agent could still show ◐ WORKING while claude waited for permission. The 10:49 repro script connected before sending its report, which the real client never does, so it missed this.

**Fix** (`src/claude_hooks.rs`). The client connects first, then streams the report from stdin into the socket (`forward_report`). A stamp now reflects when the hook started, whatever the report's size. The protocol is unchanged: the session id on the first line, then the JSON.

**Verified end to end** through the real client, with a script in the session scratchpad (`repro/hookorder_client.py`):
- It starts a `dispatcher hook` whose 2 MB report arrives on stdin over 300 ms, the way claude writes it, and 50 ms later a second one with a permission request.
- Before the fix: ◐ WORKING. After: ▲ NEEDS INPUT, three runs out of three.
- A short real claude turn still went ◐ WORKING → ✓ DONE.
- With no dispatcher listening, `dispatcher hook` still fails loudly: `dispatcher isn't listening on …`, exit 1.

**Test.** `reports_keep_the_order_their_hooks_started_in` replaces `reports_carry_the_order_they_were_sent_in`. It sends both reports through `forward_report`, the first one with a payload that arrives slowly. It fails when the old read-then-connect order is put back, and passes with the fix. All CI steps are clean: fmt, clippy, the release build, 86 tests (five runs in a row) and `cargo audit`.

---

## 2026-11-29 10:49 EST: Two serious code-review findings fixed: hook order and the Tab freeze

**Request.** A `/code-review` of the uncommitted work found two serious problems, and you asked for both to be fixed. Its smaller findings are not fixed yet.

**1. Hook reports could be applied out of order** (`src/claude_hooks.rs`, `src/agent_status.rs`, `src/app_event.rs`, `src/app.rs`).
- **Cause.** Since 2026-11-28 each hook report is read on its own thread, so a stalled hook can't hold up the others. A large report takes longer to read and parse than a small one sent after it. An agent's status keeps the last report it applied, so the older report could win. Example: claude runs two tools at once, the small "needs permission" report lands before a large "tool finished" report, and the agent shows ◐ WORKING while claude is blocked.
- **Fix.** The listener stamps each report with the moment its connection was accepted, in the order claude sent them. `AppEvent::ClaudeHook` carries that stamp. `AgentActivity::apply` ignores a report sent before the one behind the current status. Reports that don't change the status, such as reminder notifications, don't move the stamp. Stalled hooks still hold up nothing, and the hook protocol is unchanged.
- **Verified end to end.** A script in the session scratchpad (`repro/hookorder.py`) opens a "tool finished" report with 2 MB of output and starts sending it. Then it sends a full permission request on a second connection, and finally finishes the first. Before the fix, the agent showed ◐ WORKING; after, ▲ NEEDS INPUT. A short real claude turn ("reply with just the word ok", the only tokens spent) still went ◐ WORKING → ✓ DONE.

**2. Tab in the folder field could freeze the app in a big or slow folder** (`src/paths.rs`).
- **Cause.** `matching_folders` asked the filesystem whether each entry was a folder, one call per entry, for every entry, before filtering by the typed name, on the thread that handles keys.
- **Fix.** Entries are filtered by name first. Whether an entry is a folder comes from the directory listing itself (`DirEntry::file_type`). Only symlinks need an extra call, to see whether they point at a folder.
- **Measured** with the slow-input log, in a test folder of 50,000 subfolders, with the folder already cached by the system: Tab took 111–117 ms to handle before, about 50 ms after. Listing a folder that size alone takes 26–50 ms, so the rest is the listing. A slow network mount would still cost one listing, but no longer one call per entry.

**Tests:**
- `a_report_sent_before_the_current_status_is_outdated` (agent_status).
- `reports_carry_the_order_they_were_sent_in` (claude_hooks).
- A symlink to a file doesn't complete as a folder (paths).
- The two hook-server tests now take turns. Both bind the same socket path (named after the process id), and the first run of the new test failed when the other test's server removed it.

All CI steps are clean: fmt, clippy `-D warnings`, the release build, 86 tests (ten runs in a row) and `cargo audit`.

---

## 2026-11-28 20:13 EST: Slow typing: measured, logged, and two blocking paths removed

**Request.** "Sometimes typing in this app gets really slow, especially when writing in the agent." First find out why. If it can't be reproduced, add profile logs, and look up whether others hit this with these tools.

**Your choices from the plan review:**
- Reproduce first, on the unchanged code, and check in with the results.
- Logging is always on, but only writes when something is slow.
- No session should hold up another one or typing, since many agents and terminals will run at once.
- After seeing the numbers: build the logging, frames written from their own thread (3c), and one thread per hook report (3e). Skipped for now: not waiting for busy screen locks (3a, 3b) and cheaper background sessions (3d). The numbers showed no effect from those.

**Reproduction on the unchanged code.** Rig: test tmux `-L dtest`, 160×48, clean env, release build, a real claude agent; nothing was submitted, so no tokens were spent. A script in the session scratchpad sent one key at a time with `tmux send-keys` and polled `tmux capture-pane` until it showed. tmux itself adds about 10 ms. `sample` ran during each scenario. Times are keypress to screen, in ms:

| Scenario | median | p90 | max |
|---|---|---|---|
| Idle agent | 33 | 38 | 40 |
| ↳ claude directly in tmux, no dispatcher | 33 | 38 | 45 |
| claude paused 1 s (`kill -STOP`) | 30 | 37 | 1017 |
| Linked shell flooding (`seq` loop) | 12 | 18 | 21 |
| Four background terminals flooding (dispatcher at ~390% CPU) | 13 | 18 | 21 |
| Slow host (a relay capping output at 50 KB/s), idle | 31 | 36 | 41 |
| **Slow host, saturated by a wide linked flood** | **131** | **136** | **137** |
| ↳ the same flood with no cap (dispatcher sent ~380 KB/s) | 15 | 20 | 21 |

Hooks normally arrived in 2 ms. With one hook connection held open and silent, the next agent's hook waited 1.8 s, the server's read timeout. A 2 MB report made `dispatcher hook` itself, and so claude, wait 1.8 s.

**What that showed:**
- **At idle, dispatcher adds nothing measurable.** claude in tmux with no dispatcher was just as fast. Both get faster (~12 ms) when the CPU is busy, so the idle ~33 ms comes from claude or macOS power saving.
- **Floods don't slow typing.** The main thread was 92–97% idle. Each flooding terminal costs about one core in its alacritty PTY reader thread.
- **A host terminal that falls behind blocked everything.** The main thread spent ~88% of its time in `write()` to stdout, and keys waited behind each write.
- **Hooks were read one at a time.** One stalled or large report held up every agent's hooks.
- **Not reproduced:** the lag in your real setup. Remaining suspects are claude itself in long sessions (below), iTerm2 falling behind, and a CPU saturated by busy terminals.

**Online reports** (searched 2026-11-28):
- Claude Code input lag in long sessions, near-full context, or large tool outputs in the history; "a fresh session fixes it": [#18943](https://claudeissues.com/issue/18943-bug-input-lag-slow-typing-echo-when-context-is-full-regression-from-2-0-x), [#53166](https://claudeissues.com/issue/53166-tui-input-lag-in-long-running-sessions-with-high-context-usage), [#19361](https://claudeissues.com/issue/19361-severe-input-lag-5s-per-keystroke-when-conversation-history-contains-large-tool).
- Lag while a reply streams: [#11761](https://claudeissues.com/issue/11761-bug-terminal-input-stutters-during-streaming-responses-array-flatmap-blocks-even).
- Lag under host CPU load: [#68758](https://claudeissues.com/issue/68758-bug-tui-input-lags-drops-keystrokes-under-heavy-host-cpu-load-e-g-compilation-ot).
- Nobody reports lag with alacritty_terminal feeding ratatui. Advice from another terminal project is not to make the UI thread wait on the screen lock for input, and to log when it does: [par-term CONCURRENCY.md](https://docs.rs/crate/par-term/0.40.0/source/docs/architecture/CONCURRENCY.md).

**Changes:**
- **Always-on slow-input logging** (`src/latency_log.rs`, new):
  - **What it follows:** each key press or paste, from the input thread reading it to the frame that shows it reaching the host. The breakdown is:
    - queued: waiting for the main loop;
    - handling;
    - waiting for the program's first output after the key;
    - drawing: until the frame with that output was written.
  - **When it writes:** a second with anything slow in it ends in one `slow second:` line, so a long slow spell can't flood the log. "Slow" means:
    - keys over 50 ms;
    - frames over 16 ms, split into rendering and writing;
    - keys a program didn't answer within 2 s.

    Each line carries that second's load: frames, bytes out, time writing, inputs, hooks, and output events per session.
  - **Logged on their own line, when they happen:**
    - waits over 5 ms for a program's screen: `PtySession::lock_screen` (`src/pty_session.rs`) replaces the old `term()` accessor everywhere on the main thread;
    - hook reports that take over 100 ms to arrive (`src/claude_hooks.rs`).
  - **At startup:** a `slow-input logging: …` line lists the thresholds. `starting session N: …` now names the session id, so ids in the reports map to agents and shells.
  - **Wiring:**
    - `AppEvent::Input` carries the time it was read;
    - `AppEvent::Redraw` carries the session and the time its output was parsed;
    - `App`'s input handlers return where the input went (`Typed::Ui` or `Typed::Program(session)`).
- **Frames written from their own thread** (`src/frame_writer.rs`, new):
  - ratatui writes into a `FrameWriter`, which only collects bytes. The main loop hands each frame to the writer thread with `FrameSender::send_frame`, and that thread writes it in one `write_all` and answers with `AppEvent::FrameWritten`.
  - While a frame is still being written, the main loop doesn't draw the next one but keeps handling keys and output. Frames merge, so a slow host makes the screen update less often but never delays the keys.
  - A failed write ends the app with `writing to the terminal failed: …` (`AppEvent::OutputFailed`).
  - On quit, `FrameSender::finish` waits for the frames already sent before the host terminal is restored.
  - Frames go out in one write instead of 1 KB pieces. `CrosstermBackend::writer_mut` is behind an unstable ratatui feature, so collector and sender share the buffer through an `Rc<RefCell<…>>` instead.
- **One thread per hook report** (`src/claude_hooks.rs` `start_hook_server`): a stalled or large report no longer holds up the others.

**Verified end to end first** (same rig, new release build):

| Scenario | before | after |
|---|---|---|
| Idle agent (median) | 33 ms | 32 ms, no log lines |
| claude paused 1 s | 1017 ms for that key | 1020 ms. Logged `1 of 11 keys over 50 ms (worst 992 ms: 0.0 ms queued, 0.0 ms handling, 992 ms waiting for session 1, 0.3 ms drawing)` |
| Linked flood (median) | 12 ms | 11 ms, no log lines; the flooding pane kept updating |
| Saturated slow host (median) | 131 ms | 130 ms. Logged `0.0 ms queued, 1.8 ms waiting for session 1, 115 ms drawing`, frames `0.3 ms rendering, 79 ms writing 3 KB` |
| Hook behind a stalled connection | 1798 ms | 2 ms |
| 2 MB hook behind a stalled connection | client blocked 1797 ms | 6 ms |
| A report sent slowly (300 ms) | (not logged) | `hook from session 1 took 305 ms to arrive (0 KB)` |

- **What changed for the saturated host:** keys now reach claude within 2 ms. Before, they waited behind each write. The `sample` main thread went from ~88% in `write()` to 99.5% idle, with the frame writer thread doing the waiting. What you see still waits for the host, because the host is what's slow; the logs now say so.
- **Also checked:**
  - the restart and close of an exited shell;
  - wheel scrollback with the `↑ 12 lines back` label;
  - bracketed paste into a shell;
  - the Ctrl+Shift shortcuts;
  - typing in the prompt bar;
  - a clean quit with no processes or sockets left;
  - the terminal restored after quitting (main screen back, exit 0);
  - first frame 4 ms after launch.

**Then unit tests (10 new):**
- `latency_log`:
  - `a_key_sent_to_a_program_is_shown_by_the_first_frame_after_its_answer`;
  - `a_key_typed_into_dispatcher_is_shown_by_the_next_frame`;
  - `fast_keys_and_frames_are_not_reported`;
  - `output_from_another_session_does_not_answer_the_key`;
  - `a_key_the_program_never_answers_is_reported_after_two_seconds`;
  - `a_slow_frame_is_split_into_rendering_and_writing`;
  - `each_report_covers_one_finished_second_then_counting_starts_over`.
- `frame_writer`:
  - `frames_reach_the_terminal_whole_and_in_order`;
  - `a_failed_write_is_reported`.
- `claude_hooks`: `a_stalled_hook_connection_does_not_hold_up_other_reports`. It fails against the old one-at-a-time server and passes with the fix.

84 tests pass. fmt, clippy `-D warnings`, the release build and `cargo audit` are clean.

**When it's slow again:** `grep -E 'slow second|waited|took .* to arrive' ~/.config/dispatcher/dispatcher.log | tail`.
- Most of the time `waiting for session N` means the program (claude) is slow.
- Most of the time `drawing` or `writing` means the host terminal.
- Most of the time `queued` means dispatcher's main loop.

To compare, `claude --resume` the same session in a plain iTerm2 tab.

---

## 2026-11-28 17:53 EST: New agent asks for the folder first, with Tab completion

**Request.** "When making a new agent I would like some folder name completion with tab. To get around the tab switching to the naming, let's just enter 1 at a time, folder name first."

**Before:** the new-agent prompt (`n` in the overview) was one bar with two fields, `name ›` and `in ›`, and Tab switched between them. So Tab couldn't complete anything.

**Now, two steps** (your choices from the plan Q&A: zsh-style cycling, and Esc on the name goes back):
- **Step 1, `in › <folder>`**, filled in with the same default folder as before:
  - Tab with one match fills it in with a trailing `/`, so the next Tab lists what's inside it.
  - Tab with several matches fills in their shared prefix and lists them in the bar. Each further Tab fills in the next one, Shift+Tab goes back, and the selected one is highlighted.
  - Any other key ends the cycle and edits as usual.
  - With no match, the bar says `no matching folders`.
  - Folders only (symlinks to folders count), case-sensitive, sorted. Hidden folders only show when what you typed starts with `.`. `~` becomes `~/`, and relative paths are taken from the launch folder.
  - Enter checks the folder. A bad one shows `✕ no such directory: …` and stays on step 1.
- **Step 2, `in <folder>   name › <placeholder>`:** the placeholder is still the unique name the agent will get. Enter starts claude, and Esc goes back to step 1 with both texts kept.
- The new-terminal prompt (`b`) is unchanged; its Tab still switches fields.

**Code:**
- `src/paths.rs`:
  - `expand_input` (`~` and relative paths), now shared by `resolve_directory` and the completion;
  - `matching_folders` → `FolderMatches { parent, names }`;
  - a test-only `test_tree::TempTree` (a folder tree in the temp dir, removed on drop).
- `src/prompt.rs`:
  - `AgentField` is replaced by `NewAgentStep { Folder, Name { cwd } }`;
  - `NewAgentForm` now holds `base_dir` and `completion: Option<FolderCompletion>` and handles its own keys;
  - the form checks its folder itself on Enter, so the app only sees `Submitted` from the name step.
- `src/app.rs`:
  - `create_agent` takes the checked `cwd` from the name step, and `bail!`s if it is called at the folder step;
  - `default_agent_name` takes that `&Path`, so the bar no longer checks the folder on every frame.
- `src/ui/bars.rs`:
  - draws both steps and the match list;
  - `visible_matches` keeps the selected match visible and counts the rest as `+N`;
  - the prompt-bar hints now give way when the bar has no room for them. They used to collide with the text (`+2tab complete`); the e2e run found this with a long path.

**Verified end to end first** (test tmux `-L dtest`, 160×48 and 80×48, clean env, release build, a throwaway folder tree in the session scratchpad):
- The default folder plus Tab gave `~/Projects/dispatcher/`, and another Tab listed `claude_tmp  src  target` (no `.git`).
- `al` + Tab gave `alp    alpha  alphabet  alpine`. Tab cycled alpha → alphabet → alpine → alpha, and Shift+Tab went back. The capture showed the selected name in white on `SELECTED`.
- Typing after a cycle carried on from `alphabet/`, and → then Tab listed inside it (`no matching folders` for an empty one).
- `.` listed `.hidden-cfg  .hidden-two`, `b` listed `beta  beta-link` (a symlink), `zzz` said no match, `~` gave `~/`, and a file was left out.
- 30 matches: `+27`, and the selected one stayed visible while cycling past the end of the list and when wrapping backwards. At 80 columns the list shrank to fit beside the hints.
- Enter on `nope` gave `✕ no such directory: nope`, and on a file gave `✕ not a directory`. Typing cleared the error.
- Esc on the name step went back to step 1 and kept the typed name, and Esc on step 1 closed the bar.
- A bracketed paste went into the folder (and cleared the list), and into the name on step 2.
- Enter, Enter started a real claude agent named `dispatcher` in `~/Projects/dispatcher`. A second new agent in the same folder showed the placeholder `dispatcher-2`. The agent was then closed.
- The new-terminal prompt still switched fields with Tab.

**Then unit tests (10 new):**
- `paths`:
  - `tab_matches_only_folders_that_start_with_the_typed_name`;
  - `tab_keeps_relative_and_home_paths_as_typed`.
- `prompt`:
  - `tab_fills_in_the_only_matching_folder_with_a_slash`;
  - `tab_fills_the_shared_prefix_then_cycles_through_the_matches`;
  - `tab_with_no_match_says_so_and_leaves_the_text`;
  - `enter_checks_the_folder_before_asking_for_the_name`;
  - `esc_on_the_name_goes_back_to_the_folder_and_esc_there_cancels`;
  - `paste_goes_into_the_current_steps_field`.
- `ui::bars`:
  - `folder_matches_that_fit_are_all_shown`;
  - `the_selected_folder_match_always_stays_visible`.

74 tests pass. fmt, clippy `-D warnings`, the release build and `cargo audit` are clean; the only warning is the known local `rust-objcopy` one.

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
