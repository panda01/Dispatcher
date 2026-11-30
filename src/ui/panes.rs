//! The agent view (agent plus its shells, stacked as an accordion) and the
//! standalone terminal view.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::layout::{pane_areas, side_stack};
use super::status::{FOLLOW_UP_TAG, agent_badge};
use super::{FrameRecord, PaneRegion, RowWriter, text_width, theme};
use crate::app::{App, Command, PaneFocus, ProcessStatus, WorktreeSetup};
use crate::paths::display_path;
use crate::terminal_view::{render_terminal, render_terminal_tail};
use crate::ui::format::compact_duration;
use crate::workspace::{Agent, ItemId, Terminal};

pub fn draw_agent_view(
    app: &App,
    agent_id: ItemId,
    body: Rect,
    buf: &mut Buffer,
    record: &mut FrameRecord,
) {
    let Some(agent) = app.workspace.agent(agent_id) else {
        return;
    };
    let shells = app.workspace.linked_terminals(agent_id);
    let areas = pane_areas(body, !shells.is_empty());
    // Resolves a focused shell that was unlinked or closed back to the agent.
    let focused_item = app.focused_item();

    draw_agent_header(
        app,
        agent,
        shells.is_empty(),
        areas.main_header,
        buf,
        record,
    );
    let main_focused = focused_item == Some(agent.id);
    draw_process(app, agent.id, areas.main, main_focused, buf, record);
    record.click(areas.main, Command::Focus(PaneFocus::Main));

    let Some(side) = areas.side else { return };
    let divider_style = Style::new().fg(if main_focused {
        theme::BORDER
    } else {
        theme::BRIGHT
    });
    for y in side.divider.y..side.divider.y + side.divider.height {
        buf.set_string(side.divider.x, y, "│", divider_style);
    }
    let expanded = app.expanded_shell_of(agent_id);
    let expanded_index = shells
        .iter()
        .position(|shell| Some(shell.id) == expanded)
        .unwrap_or(0);
    let stack = side_stack(side.column, shells.len(), expanded_index);
    for (shell, slot) in shells.iter().zip(&stack.slots) {
        if slot.header.height == 0 {
            continue;
        }
        let focused = focused_item == Some(shell.id);
        // The whole header focuses the shell; its buttons are registered after, so they win.
        record.click(slot.header, Command::Focus(PaneFocus::Shell(shell.id)));
        draw_terminal_header(app, shell, true, focused, slot.header, buf, record);
        if slot.expanded {
            draw_process(app, shell.id, slot.body, focused, buf, record);
        } else {
            draw_process_tail(app, shell.id, slot.body, buf);
        }
        record.click(slot.body, Command::Focus(PaneFocus::Shell(shell.id)));
    }
    let mut button_row = RowWriter::new(buf, stack.add_button);
    let button = button_row.text(
        &format!(" + terminal next to {} ", agent.name),
        theme::muted(),
    );
    record.click(button, Command::NewTerminal);
}

pub fn draw_terminal_view(
    app: &App,
    terminal_id: ItemId,
    body: Rect,
    buf: &mut Buffer,
    record: &mut FrameRecord,
) {
    let Some(terminal) = app.workspace.terminal(terminal_id) else {
        return;
    };
    let areas = pane_areas(body, false);
    draw_terminal_header(app, terminal, false, true, areas.main_header, buf, record);
    draw_process(app, terminal.id, areas.main, true, buf, record);
}

/// "api-refactor   claude · ~/code/shop-api   ▲ NEEDS INPUT · 2m     ↳ no terminal linked  + link terminal"
fn draw_agent_header(
    app: &App,
    agent: &Agent,
    offer_link: bool,
    area: Rect,
    buf: &mut Buffer,
    record: &mut FrameRecord,
) {
    let mut row = RowWriter::new(buf, area);
    row.text(" ", theme::text());
    row.text(&agent.name, theme::bright_bold());
    row.text(
        &format!("   claude · {}", display_path(&agent.cwd)),
        theme::muted(),
    );
    let badge = agent_badge(app, agent.id);
    let elapsed = badge
        .elapsed
        .map(|elapsed| format!(" · {elapsed}"))
        .unwrap_or_default();
    row.text(
        &format!("   {} {}{elapsed}", badge.glyph, badge.label),
        badge.style,
    );
    if badge.follow_up.is_some() {
        row.text(&format!("   {FOLLOW_UP_TAG}"), theme::follow_up());
    }
    draw_scrollback_chip(app, agent.id, Style::new(), &mut row);
    if offer_link {
        let hint = "↳ no terminal linked  ";
        let button = "+ link terminal ";
        row.align_right(text_width(hint) + text_width(button));
        row.text(hint, theme::muted());
        let area = row.text(button, theme::text());
        record.click(area, Command::LinkTerminal(agent.id));
    }
}

/// "↳ api-dev  ● up 42m      restart  unlink  ×" (side pane) or
/// "web-dev  npm run dev · ~/code/web  ● up 42m      restart  ×" (standalone).
fn draw_terminal_header(
    app: &App,
    terminal: &Terminal,
    is_side_pane: bool,
    focused: bool,
    area: Rect,
    buf: &mut Buffer,
    record: &mut FrameRecord,
) {
    let base = if focused && is_side_pane {
        theme::panel()
    } else {
        Style::new()
    };
    let mut row = RowWriter::filled(buf, area, base);
    let name_style = if focused {
        theme::bright_bold()
    } else {
        theme::text().add_modifier(Modifier::BOLD)
    };
    if is_side_pane {
        row.text(" ↳ ", base.patch(theme::muted()));
    } else {
        row.text(" ", base);
    }
    row.text(&terminal.name, base.patch(name_style));
    if !is_side_pane {
        let command = terminal.command.as_deref().unwrap_or("shell");
        row.text(
            &format!("   {command} · {}", display_path(&terminal.cwd)),
            base.patch(theme::muted()),
        );
    }
    row.text("  ", base);
    let process_status = app.process_status(terminal.id);
    let (status, status_style) = process_badge(process_status);
    row.text(&status, base.patch(status_style));
    if let ProcessStatus::Exited { since, .. } = process_status {
        row.text(
            &format!(" · {}", compact_duration(since.elapsed())),
            base.patch(theme::muted()),
        );
    }
    draw_scrollback_chip(app, terminal.id, base, &mut row);

    let mut buttons = vec![(" restart ", Command::Restart(terminal.id))];
    if is_side_pane {
        buttons.push((" unlink ", Command::Unlink(terminal.id)));
    }
    buttons.push((" × ", Command::Close(terminal.id)));
    let width: u16 = buttons.iter().map(|(label, _)| text_width(label)).sum();
    row.align_right(width);
    for (label, command) in buttons {
        let area = row.text(label, base.patch(theme::muted()));
        record.click(area, command);
    }
}

/// Draws a program's screen; for the focused pane, also its cursor.
fn draw_process(
    app: &App,
    item: ItemId,
    area: Rect,
    focused: bool,
    buf: &mut Buffer,
    record: &mut FrameRecord,
) {
    record.panes.push(PaneRegion { area, item });
    let Some(process) = app.processes.get(&item) else {
        draw_not_running(app, item, area, buf);
        return;
    };
    let cursor = render_terminal(&process.pty.lock_screen(), area, buf);
    match process.pty.exit {
        Some(code) => {
            if area.height > 0 {
                let last_row = Rect {
                    y: area.y + area.height - 1,
                    height: 1,
                    ..area
                };
                let mut row = RowWriter::filled(buf, last_row, theme::panel());
                row.text(
                    &format!(" {} · enter restart · ⌃⇧W close", exit_label(code)),
                    theme::panel().patch(theme::error()),
                );
            }
        }
        None if focused => record.cursor = cursor,
        None => {}
    }
}

/// What a pane without a process shows: the agent's worktree being created,
/// why creating it failed (git's message, one line per row), or just that
/// nothing is running.
fn draw_not_running(app: &App, item: ItemId, area: Rect, buf: &mut Buffer) {
    let lines: Vec<(String, Style)> = match app.worktree_setup(item) {
        Some(WorktreeSetup::Creating { branch, .. }) => vec![(
            format!(" creating worktree for branch {branch} from origin's default branch…"),
            theme::muted(),
        )],
        Some(WorktreeSetup::Failed(error)) => {
            let mut lines = vec![(" couldn't create the worktree:".to_string(), theme::error())];
            lines.extend(
                error
                    .lines()
                    .map(|line| (format!("   {line}"), theme::error())),
            );
            lines.push((" ⌃⇧W close".to_string(), theme::muted()));
            lines
        }
        None => vec![(" not running · ⌃⇧W close".to_string(), theme::muted())],
    };
    for ((text, style), y) in lines.iter().zip(area.y..area.y + area.height) {
        RowWriter::new(
            buf,
            Rect {
                y,
                height: 1,
                ..area
            },
        )
        .text(text, *style);
    }
}

/// A collapsed shell: just its newest lines, no cursor. It takes no wheel events:
/// its rows don't line up with the program's screen.
fn draw_process_tail(app: &App, item: ItemId, area: Rect, buf: &mut Buffer) {
    if let Some(process) = app.processes.get(&item) {
        render_terminal_tail(&process.pty.lock_screen(), area, buf);
    }
}

/// The "↑ 88 lines back" chip, while the pane shows its history rather than live output.
fn draw_scrollback_chip(app: &App, item: ItemId, base: Style, row: &mut RowWriter) {
    let lines_back = app
        .processes
        .get(&item)
        .map_or(0, |process| process.pty.scrollback_offset());
    let Some(label) = scrollback_label(lines_back) else {
        return;
    };
    row.text("   ", base);
    row.text(&label, theme::selected().patch(theme::bright_bold()));
}

/// " ↑ 88 lines back ", or `None` on the live screen.
fn scrollback_label(lines_back: usize) -> Option<String> {
    match lines_back {
        0 => None,
        1 => Some(" ↑ 1 line back ".to_string()),
        lines => Some(format!(" ↑ {lines} lines back ")),
    }
}

/// "○ exited", "✕ exit 1" or "✕ stopped" (killed by a signal).
fn exit_label(code: Option<i32>) -> String {
    match code {
        Some(0) => "○ exited".to_string(),
        Some(code) => format!("✕ exit {code}"),
        None => "✕ stopped".to_string(),
    }
}

/// "● up 42m" while running, otherwise the exit label.
pub fn process_badge(status: ProcessStatus) -> (String, Style) {
    match status {
        ProcessStatus::Running { since } => (
            format!("● up {}", compact_duration(since.elapsed())),
            theme::working(),
        ),
        ProcessStatus::Exited { code: Some(0), .. } => (exit_label(Some(0)), theme::muted()),
        ProcessStatus::Exited { code, .. } => (exit_label(code), theme::error()),
        ProcessStatus::NotStarted => ("○ not running".to_string(), theme::muted()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scrollback_chip_only_shows_in_history() {
        assert_eq!(scrollback_label(0), None);
        assert_eq!(scrollback_label(1).as_deref(), Some(" ↑ 1 line back "));
        assert_eq!(scrollback_label(88).as_deref(), Some(" ↑ 88 lines back "));
    }
}
