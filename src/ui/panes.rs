//! The agent view (agent plus its linked terminal) and the standalone terminal view.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::layout::pane_areas;
use super::status::agent_badge;
use super::{FrameRecord, PaneRegion, RowWriter, text_width, theme};
use crate::app::{App, Command, PaneFocus, ProcessStatus};
use crate::paths::display_path;
use crate::terminal_view::render_terminal;
use crate::ui::format::compact_duration;
use crate::workspace::{Agent, ItemId, Terminal};

pub fn draw_agent_view(app: &App, agent_id: ItemId, focus: PaneFocus, body: Rect, buf: &mut Buffer, record: &mut FrameRecord) {
    let Some(agent) = app.workspace.agent(agent_id) else { return };
    let linked = app.workspace.linked_terminal(agent_id);
    let areas = pane_areas(body, linked.is_some());

    draw_agent_header(app, agent, linked.is_none(), areas.main_header, buf, record);
    let main_focused = focus == PaneFocus::Main || linked.is_none();
    draw_process(app, agent.id, areas.main, main_focused, buf, record);
    record.click(areas.main, Command::Focus(PaneFocus::Main));

    if let (Some(terminal), Some(side)) = (linked, areas.side) {
        let side_focused = !main_focused;
        let divider_style = Style::new().fg(if side_focused { theme::BRIGHT } else { theme::BORDER });
        for y in side.divider.y..side.divider.y + side.divider.height {
            buf.set_string(side.divider.x, y, "│", divider_style);
        }
        draw_terminal_header(app, terminal, true, side_focused, side.header, buf, record);
        draw_process(app, terminal.id, side.pane, side_focused, buf, record);
        record.click(side.pane, Command::Focus(PaneFocus::Side));
    }
}

pub fn draw_terminal_view(app: &App, terminal_id: ItemId, body: Rect, buf: &mut Buffer, record: &mut FrameRecord) {
    let Some(terminal) = app.workspace.terminal(terminal_id) else { return };
    let areas = pane_areas(body, false);
    draw_terminal_header(app, terminal, false, true, areas.main_header, buf, record);
    draw_process(app, terminal.id, areas.main, true, buf, record);
}

/// "api-refactor   claude · ~/code/shop-api   ▲ NEEDS INPUT · 2m     ↳ no terminal linked  + link terminal"
fn draw_agent_header(app: &App, agent: &Agent, offer_link: bool, area: Rect, buf: &mut Buffer, record: &mut FrameRecord) {
    let mut row = RowWriter::new(buf, area);
    row.text(" ", theme::text());
    row.text(&agent.name, theme::bright_bold());
    row.text(&format!("   claude · {}", display_path(&agent.cwd)), theme::muted());
    let badge = agent_badge(app, agent.id);
    let elapsed = badge.elapsed.map(|elapsed| format!(" · {elapsed}")).unwrap_or_default();
    row.text(&format!("   {} {}{elapsed}", badge.glyph, badge.label), badge.style);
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
    let base = if focused && is_side_pane { theme::panel() } else { Style::new() };
    let mut row = RowWriter::filled(buf, area, base);
    let name_style = if focused { theme::bright_bold() } else { theme::text().add_modifier(Modifier::BOLD) };
    if is_side_pane {
        row.text(" ↳ ", base.patch(theme::muted()));
    } else {
        row.text(" ", base);
    }
    row.text(&terminal.name, base.patch(name_style));
    if !is_side_pane {
        let command = terminal.command.as_deref().unwrap_or("shell");
        row.text(&format!("   {command} · {}", display_path(&terminal.cwd)), base.patch(theme::muted()));
    }
    row.text("  ", base);
    let (status, status_style) = process_badge(app.process_status(terminal.id));
    row.text(&status, base.patch(status_style));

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
fn draw_process(app: &App, item: ItemId, area: Rect, focused: bool, buf: &mut Buffer, record: &mut FrameRecord) {
    record.panes.push(PaneRegion { area, item });
    let Some(process) = app.processes.get(&item) else {
        RowWriter::new(buf, area).text(" not running · ⌃⇧W close", theme::muted());
        return;
    };
    let cursor = render_terminal(&process.pty.term().lock(), area, buf);
    match process.pty.exit {
        Some(code) => {
            if area.height > 0 {
                let last_row = Rect { y: area.y + area.height - 1, height: 1, ..area };
                let mut row = RowWriter::filled(buf, last_row, theme::panel());
                row.text(&format!(" {} · enter restart · ⌃⇧W close", exit_label(code)), theme::panel().patch(theme::error()));
            }
        },
        None if focused => record.cursor = cursor,
        None => {},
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
        ProcessStatus::Running { since } => (format!("● up {}", compact_duration(since.elapsed())), theme::working()),
        ProcessStatus::Exited(Some(0)) => (exit_label(Some(0)), theme::muted()),
        ProcessStatus::Exited(code) => (exit_label(code), theme::error()),
        ProcessStatus::NotStarted => ("○ not running".to_string(), theme::muted()),
    }
}
