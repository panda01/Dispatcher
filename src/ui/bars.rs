//! The tab bar at the top, and the bottom bar: key hints, a notice, or the prompt.

use crossterm::cursor::SetCursorStyle;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use super::status::agent_badge;
use super::{FrameRecord, RowWriter, text_width, theme};
use crate::app::{App, Command, OverviewEntry, PaneFocus, ProcessStatus, View};
use crate::paths::display_path;
use crate::prompt::{
    Completion, NameEffect, NewAgentStep, Prompt, PromptKind, TerminalField, TextField,
};
use crate::terminal_view::CursorPlacement;

pub fn draw_tab_bar(app: &App, area: Rect, buf: &mut Buffer, record: &mut FrameRecord) {
    let mut row = RowWriter::new(buf, area);
    let overview_active = app.view == View::Overview;
    let style = if overview_active {
        theme::panel().patch(theme::bright_bold())
    } else {
        theme::text()
    };
    let tab = row.text(" overview ", style);
    record.click(tab, Command::ShowOverview);

    let active_agent = app.viewed_agent();
    for agent in &app.workspace.agents {
        row.text("│", Style::new().fg(theme::BORDER));
        let active = active_agent == Some(agent.id);
        let base = if active { theme::panel() } else { Style::new() };
        let badge = agent_badge(app, agent.id);
        let (marker, marker_style) = badge.marker();
        let finished =
            marker == "✓" || matches!(app.process_status(agent.id), ProcessStatus::Exited { .. });
        let name_style = match (active, finished) {
            (true, _) => theme::bright_bold(),
            (false, true) => theme::muted(),
            (false, false) => theme::text(),
        };
        let start = row.text(&format!(" {marker} "), base.patch(marker_style));
        let name = row.text(&format!("{} ", agent.name), base.patch(name_style));
        record.click(
            Rect {
                width: name.x + name.width - start.x,
                ..start
            },
            Command::Open(agent.id),
        );
        let close = row.text("× ", base.patch(theme::muted()));
        record.click(close, Command::Close(agent.id));
    }
    row.text("│", Style::new().fg(theme::BORDER));

    // "▲ 2 waiting" (or "1 more waiting" while looking at a waiting agent) jumps to the next one.
    let waiting = app.waiting_agents();
    let viewing_a_waiting_agent = app
        .viewed_agent()
        .is_some_and(|agent| waiting.contains(&agent));
    let others = waiting.len() - usize::from(viewing_a_waiting_agent);
    if others > 0 {
        let label = if viewing_a_waiting_agent {
            format!(" ▲ {others} more waiting ")
        } else {
            format!(" ▲ {others} waiting ")
        };
        row.align_right(text_width(&label) + 1);
        let badge = row.text(&label, theme::on_alert());
        record.click(badge, Command::NextWaiting);
    }
}

/// "▲ api-refactor needs input   Allow this edit to src/routes.ts?   ⌃⇧N or click to jump there  ×"
/// Shown in place of the key hints, so the panes never change size when an alert comes and goes.
fn draw_alert_banner(app: &App, area: Rect, buf: &mut Buffer, record: &mut FrameRecord) -> bool {
    let Some((agent, activity)) = app.alert() else {
        return false;
    };
    let Some(name) = app.workspace.agent(agent).map(|agent| agent.name.as_str()) else {
        return false;
    };
    let style = theme::on_alert();
    let mut row = RowWriter::filled(buf, area, style);
    row.text(&format!(" ▲ {name} needs input   "), style);
    if let Some(question) = &activity.attention {
        row.text(
            question,
            style.remove_modifier(ratatui::style::Modifier::BOLD),
        );
    }
    let jump = "⌃⇧N or click to jump there   ";
    let dismiss = " × ";
    row.align_right(text_width(jump) + text_width(dismiss));
    row.text(jump, style.remove_modifier(ratatui::style::Modifier::BOLD));
    let dismiss_area = row.text(dismiss, style);
    record.click(area, Command::Open(agent));
    record.click(dismiss_area, Command::DismissAlert(agent));
    true
}

/// (key, what it does, what clicking the hint runs)
type KeyHint<'a> = (&'a str, &'a str, Option<Command>);

pub fn draw_key_bar(app: &App, area: Rect, buf: &mut Buffer, record: &mut FrameRecord) {
    if let Some(notice) = &app.notice {
        let mut row = RowWriter::filled(buf, area, theme::panel());
        row.text(&format!(" {notice}"), theme::panel().patch(theme::error()));
        return;
    }
    if draw_alert_banner(app, area, buf, record) {
        return;
    }
    let selected = app.selected_overview_item();
    // Owns the ⌃⇧T label, which names where focus goes next.
    let focus_label: String;
    let (left, right): (Vec<KeyHint>, Vec<KeyHint>) = match app.view {
        View::Overview
            if let Some(OverviewEntry::Folder(folder)) = app.selected_overview_entry() =>
        {
            let mut left = vec![("enter", "reopen", Some(Command::ReopenFolder(folder)))];
            let is_worktree = app
                .project_folders()
                .get(folder)
                .is_some_and(|folder| !folder.is_root);
            if is_worktree {
                left.push((
                    "x",
                    "remove worktree",
                    Some(Command::RemoveWorktree(folder)),
                ));
            }
            left.extend([
                ("n", "+ agent", Some(Command::NewAgent)),
                ("b", "+ terminal", Some(Command::NewTerminal)),
                ("↑↓", "select", None),
            ]);
            (left, vec![("q", "quit", Some(Command::Quit))])
        }
        View::Overview => (
            vec![
                ("enter", "open", selected.map(Command::Open)),
                ("tab", "next waiting", Some(Command::NextWaiting)),
                ("1-3", "quick answer", None),
                ("n", "+ agent", Some(Command::NewAgent)),
                ("b", "+ terminal", Some(Command::NewTerminal)),
                ("x", "close", selected.map(Command::Close)),
                ("↑↓", "select", None),
            ],
            vec![("q", "quit", Some(Command::Quit))],
        ),
        View::Agent { focus, .. } => {
            let mut left = vec![
                ("⌃G", "overview", Some(Command::ShowOverview)),
                ("⌃⇧N", "next waiting", Some(Command::NextWaiting)),
            ];
            if let Some(next) = app.next_focus() {
                focus_label = next_focus_label(app, focus, next);
                left.push(("⌃⇧T", focus_label.as_str(), Some(Command::ToggleFocus)));
            }
            left.push(("⌃⇧B", "+ terminal", Some(Command::NewTerminal)));
            (
                left,
                vec![("⌃⇧W", "close", app.focused_item().map(Command::Close))],
            )
        }
        View::Terminal { terminal } => (
            vec![
                ("⌃G", "overview", Some(Command::ShowOverview)),
                ("⌃⇧N", "next waiting", Some(Command::NextWaiting)),
                ("⌃⇧B", "+ terminal", Some(Command::NewTerminal)),
            ],
            vec![("⌃⇧W", "close", Some(Command::Close(terminal)))],
        ),
    };
    let base = theme::panel();
    let mut row = RowWriter::filled(buf, area, base);
    row.text(" ", base);
    write_hints(&mut row, &left, base, record);
    let right_width: u16 = right
        .iter()
        .map(|(key, label, _)| text_width(key) + text_width(label) + 4)
        .sum();
    row.align_right(right_width);
    write_hints(&mut row, &right, base, record);
}

/// "focus terminal" from the agent, "focus storybook" between shells, "focus agent" from the last.
fn next_focus_label(app: &App, current: PaneFocus, next: PaneFocus) -> String {
    match (current, next) {
        (_, PaneFocus::Main) => "focus agent".to_string(),
        (PaneFocus::Main, PaneFocus::Shell(_)) => "focus terminal".to_string(),
        (PaneFocus::Shell(_), PaneFocus::Shell(shell)) => {
            let name = app
                .workspace
                .terminal(shell)
                .map_or("terminal", |terminal| terminal.name.as_str());
            format!("focus {name}")
        }
    }
}

fn write_hints(row: &mut RowWriter, hints: &[KeyHint], base: Style, record: &mut FrameRecord) {
    for (key, label, command) in hints {
        let start = row.text(key, base.patch(Style::new().fg(theme::BRIGHT)));
        let end = row.text(&format!(" {label}"), base.patch(theme::muted()));
        row.text("   ", base);
        if let Some(command) = command {
            record.click(
                Rect {
                    width: end.x + end.width - start.x,
                    ..start
                },
                *command,
            );
        }
    }
}

pub fn draw_prompt_bar(
    app: &App,
    prompt: &Prompt,
    area: Rect,
    buf: &mut Buffer,
    record: &mut FrameRecord,
) {
    let base = theme::panel();
    let mut row = RowWriter::filled(buf, area, base);
    let label = |focused: bool| {
        base.patch(if focused {
            Style::new().fg(theme::BRIGHT)
        } else {
            theme::muted()
        })
    };
    let mut cursor = None;
    let hints = match &prompt.kind {
        PromptKind::NewAgent(form) => {
            row.text(" new agent   ", base.patch(theme::muted()));
            match &form.step {
                NewAgentStep::Folder => {
                    row.text("in › ", label(true));
                    write_field(&mut row, &form.directory, true, "", &mut cursor);
                    if let Some(completion) = &form.completion {
                        row.text("    ", base);
                        // Leave room for the hints, which are drawn last.
                        let room_end = (area.x + area.width)
                            .saturating_sub(text_width(FOLDER_STEP_HINTS) + 1 + HINT_GAP);
                        write_matches(&mut row, completion, "no matching folders", room_end);
                    }
                    FOLDER_STEP_HINTS
                }
                NewAgentStep::Name {
                    cwd,
                    repo,
                    git_problem,
                } => {
                    row.text("in ", label(false));
                    row.text(&display_path(cwd), base.patch(theme::text()));
                    row.text("    ", base);
                    row.text("name › ", label(true));
                    // The placeholder is the name the agent will get if this stays empty.
                    let default_name = app.default_agent_name(cwd);
                    write_field(&mut row, &form.name, true, &default_name, &mut cursor);
                    let hints = if repo.is_some() {
                        REPO_NAME_STEP_HINTS
                    } else {
                        NAME_STEP_HINTS
                    };
                    row.text("    ", base);
                    match (&form.completion, git_problem) {
                        (Some(completion), _) => {
                            let room_end = (area.x + area.width)
                                .saturating_sub(text_width(hints) + 1 + HINT_GAP);
                            write_matches(&mut row, completion, "no other worktrees", room_end);
                        }
                        // Said whatever the name, so it's clear why no worktree will be made.
                        (None, Some(problem)) => {
                            let first_line = problem.lines().next().unwrap_or_default();
                            row.text(
                                &format!("✕ git failed, name only: {first_line}"),
                                base.patch(theme::error()),
                            );
                        }
                        (None, None) => write_name_effect(&mut row, form.name_effect()),
                    }
                    hints
                }
            }
        }
        PromptKind::NewTerminal(form) => {
            row.text(" new terminal   ", base.patch(theme::muted()));
            let command_focused = form.focus == TerminalField::Command;
            row.text("› ", label(command_focused));
            write_field(
                &mut row,
                &form.command,
                command_focused,
                "interactive shell",
                &mut cursor,
            );
            row.text("    ", base);
            let directory_focused = form.focus == TerminalField::Directory;
            row.text("in › ", label(directory_focused));
            write_field(
                &mut row,
                &form.directory,
                directory_focused,
                "",
                &mut cursor,
            );
            row.text("    ", base);
            let link_focused = form.focus == TerminalField::Link;
            row.text("link to ", label(link_focused));
            let choice = form
                .link_choices
                .get(form.link_index)
                .map_or("none", |choice| choice.label.as_str());
            row.text(&format!("‹ {choice} ›"), label(link_focused));
            if link_focused {
                "←→ choose · enter start · esc cancel"
            } else {
                "enter start · tab next field · esc cancel"
            }
        }
        PromptKind::LinkTerminal(form) => {
            row.text(
                &format!(" link a terminal to {}   ", form.agent_name),
                base.patch(theme::muted()),
            );
            let choice = form
                .choices
                .get(form.index)
                .map_or("none", |(_, label)| label.as_str());
            row.text(&format!("‹ {choice} ›"), label(true));
            "←→ choose · enter link · esc cancel"
        }
        PromptKind::Confirm(confirmation) => {
            row.text(
                &format!(" {}", confirmation.question),
                base.patch(theme::bright_bold()),
            );
            row.text("   ", base);
            row.text("y", base.patch(Style::new().fg(theme::BRIGHT)));
            row.text(
                &format!(" {}", confirmation.confirm_label),
                base.patch(theme::muted()),
            );
            row.text("   ", base);
            row.text("n", base.patch(Style::new().fg(theme::BRIGHT)));
            row.text(" cancel", base.patch(theme::muted()));
            ""
        }
    };
    if let Some(error) = &prompt.error {
        row.text(&format!("    ✕ {error}"), base.patch(theme::error()));
    }
    // The hints give way when what's in the bar leaves no room for them.
    let hints_width = text_width(hints) + 1;
    if !hints.is_empty() && row.x() + HINT_GAP + hints_width <= area.x + area.width {
        row.align_right(hints_width);
        row.text(hints, base.patch(theme::muted()));
    }
    record.cursor = cursor;
}

const FOLDER_STEP_HINTS: &str = "tab complete · enter next · esc cancel";
const NAME_STEP_HINTS: &str = "enter start · esc back";
const REPO_NAME_STEP_HINTS: &str = "tab worktrees · enter start · esc back";
/// Columns kept free between the folder matches and the hints.
const HINT_GAP: u16 = 2;
/// Room kept for the `  +N` count of matches that don't fit.
const MORE_MATCHES_WIDTH: u16 = 6;
const MATCH_SEPARATOR: &str = "  ";

/// What the typed name will do, after the name field. A plain label says nothing.
fn write_name_effect(row: &mut RowWriter, effect: NameEffect) {
    let base = theme::panel();
    match effect {
        NameEffect::Label => {}
        NameEffect::ExistingWorktree { .. } => {
            row.text("⎇ existing worktree", base.patch(theme::working()));
        }
        NameEffect::NewWorktree { branch, .. } => {
            row.text(
                &format!("⎇ new worktree + branch {branch}"),
                base.patch(theme::working()),
            );
        }
        NameEffect::NotARepo => {
            row.text("not a git repo: name only", base.patch(theme::muted()));
        }
    }
}

/// Lists the matches a Tab offered (folders or worktrees), up to column
/// `room_end`. The selected one is highlighted and always shown; `+N` counts the
/// ones that don't fit. `none_text` is shown when there are none.
fn write_matches(row: &mut RowWriter, completion: &Completion, none_text: &str, room_end: u16) {
    let base = theme::panel();
    let names = &completion.matches.names;
    if names.is_empty() {
        row.text(none_text, base.patch(theme::muted()));
        return;
    }
    let room = room_end.saturating_sub(row.x());
    let (start, end) = visible_matches(names, completion.selected, room);
    for (index, name) in names.iter().enumerate().take(end).skip(start) {
        if index > start {
            row.text(MATCH_SEPARATOR, base);
        }
        let style = if completion.selected == Some(index) {
            theme::selected().fg(theme::BRIGHT)
        } else {
            base.patch(theme::muted())
        };
        row.text(name, style);
    }
    let hidden = names.len() - (end - start);
    if hidden > 0 {
        row.text(&format!("  +{hidden}"), base.patch(theme::muted()));
    }
}

/// The range of `names` to draw in `room` columns: from the start, or from the
/// selected match when it wouldn't fit otherwise. Always at least one name.
fn visible_matches(names: &[String], selected: Option<usize>, room: u16) -> (usize, usize) {
    let fitting_from = |start: usize| {
        let mut used = 0;
        let mut end = start;
        for name in &names[start..] {
            let separator = if end > start {
                text_width(MATCH_SEPARATOR)
            } else {
                0
            };
            let width = separator + text_width(name);
            let some_hidden = start > 0 || end + 1 < names.len();
            let reserve = if some_hidden { MORE_MATCHES_WIDTH } else { 0 };
            if end > start && used + width + reserve > room {
                break;
            }
            used += width;
            end += 1;
        }
        end
    };
    let end = fitting_from(0);
    match selected {
        Some(index) if index >= end => (index, fitting_from(index)),
        _ => (0, end),
    }
}

/// Writes a text field; the focused one gets the cursor, an empty one shows a placeholder.
fn write_field(
    row: &mut RowWriter,
    field: &TextField,
    focused: bool,
    placeholder: &str,
    cursor: &mut Option<CursorPlacement>,
) {
    let base = theme::panel();
    let start = row.x();
    if field.text().is_empty() {
        row.text(placeholder, base.patch(theme::muted()));
    } else {
        let style = if focused {
            Style::new().fg(theme::BRIGHT)
        } else {
            theme::text()
        };
        row.text(field.text(), base.patch(style));
    }
    if focused {
        let before_cursor: String = field.text().chars().take(field.cursor()).collect();
        let x = start + text_width(&before_cursor);
        *cursor = Some(CursorPlacement {
            position: Position::new(x, row.y()),
            style: SetCursorStyle::SteadyBar,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_names(count: usize) -> Vec<String> {
        (0..count).map(|index| format!("folder-{index}")).collect()
    }

    #[test]
    fn folder_matches_that_fit_are_all_shown() {
        let names = folder_names(3);
        assert_eq!(visible_matches(&names, None, 200), (0, 3));
        assert_eq!(visible_matches(&names, Some(2), 200), (0, 3));
    }

    #[test]
    fn the_selected_folder_match_always_stays_visible() {
        // Each name is 8 columns, 10 with its separator; 6 more are kept for "+N".
        let names = folder_names(10);
        assert_eq!(visible_matches(&names, None, 34), (0, 3));
        assert_eq!(visible_matches(&names, Some(1), 34), (0, 3));
        assert_eq!(visible_matches(&names, Some(5), 34), (5, 8));
        assert_eq!(visible_matches(&names, Some(9), 34), (9, 10));
        // With no room at all, the selected one is still drawn.
        assert_eq!(visible_matches(&names, Some(4), 0), (4, 5));
    }
}
