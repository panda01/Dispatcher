//! The overview: every agent (a list for now; live tiles come later), the
//! PROJECTS section with each project's worktrees, and the TERMINALS strip.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use super::layout::overview_areas;
use super::panes::process_badge;
use super::status::{FOLLOW_UP_TAG, agent_badge};
use super::{FrameRecord, RowWriter, text_width, theme};
use crate::app::{App, Command, OverviewEntry, ProcessStatus};
use crate::paths::display_path;

const DIRECTORY_COLUMN: u16 = 26;
const STATUS_COLUMN: u16 = 62;
const LINK_COLUMN: u16 = 86;

pub fn draw(app: &App, body: Rect, buf: &mut Buffer, record: &mut FrameRecord) {
    let areas = overview_areas(body);
    let rows_used = draw_agent_list(app, areas.agents, buf, record);
    let projects_area = Rect {
        y: areas.agents.y + rows_used,
        height: areas.agents.height.saturating_sub(rows_used),
        ..areas.agents
    };
    draw_projects(app, projects_area, buf, record);
    draw_terminals_strip(app, areas.terminals_strip, buf, record);
}

/// Draws the agents and returns how many rows from the top of `area` it used.
fn draw_agent_list(app: &App, area: Rect, buf: &mut Buffer, record: &mut FrameRecord) -> u16 {
    let selected = app.selected_overview_item();
    if app.workspace.agents.is_empty() {
        let lines = [
            "No agents yet.",
            "Press n to start claude in a directory, or b to open a terminal.",
        ];
        for (offset, line) in lines.iter().enumerate() {
            let row = Rect {
                y: area.y + 1 + offset as u16,
                height: 1,
                ..area
            };
            if row.y < area.y + area.height {
                RowWriter::new(buf, row).text(&format!("  {line}"), theme::muted());
            }
        }
        return 1 + lines.len() as u16;
    }
    for (index, agent) in app.workspace.agents.iter().enumerate() {
        let y = area.y + 1 + index as u16;
        if y >= area.y + area.height {
            break;
        }
        let row_area = Rect {
            y,
            height: 1,
            ..area
        };
        let is_selected = selected == Some(agent.id);
        let base = if is_selected {
            theme::selected()
        } else {
            Style::new()
        };
        let badge = agent_badge(app, agent.id);
        let mut row = RowWriter::filled(buf, row_area, base);
        row.text(
            if is_selected { " › " } else { "   " },
            base.patch(theme::bright_bold()),
        );
        let (marker, marker_style) = badge.marker();
        row.text(&format!("{marker} "), base.patch(marker_style));
        let name_style = match (badge.needs_input, is_selected) {
            (true, _) => theme::alert(),
            (false, true) => theme::bright_bold(),
            (false, false) => theme::text(),
        };
        row.text(&agent.name, base.patch(name_style));
        row.pad_to(DIRECTORY_COLUMN, base);
        row.text(
            &format!("claude · {}", display_path(&agent.cwd)),
            base.patch(theme::muted()),
        );
        row.pad_to(STATUS_COLUMN, base);
        let elapsed = badge
            .elapsed
            .map(|elapsed| format!(" · {elapsed}"))
            .unwrap_or_default();
        row.text(
            &format!("{}{elapsed}", badge.label),
            base.patch(badge.style),
        );
        row.pad_to(LINK_COLUMN, base);
        // "↳ web-dev ● · storybook ✕ exit 1"
        let shells = app.workspace.linked_terminals(agent.id);
        if shells.is_empty() {
            row.text("↳ no terminal", base.patch(theme::muted()));
        }
        for (index, shell) in shells.iter().enumerate() {
            row.text(
                if index == 0 { "↳ " } else { " · " },
                base.patch(theme::muted()),
            );
            row.text(&format!("{} ", shell.name), base.patch(theme::text()));
            let status = app.process_status(shell.id);
            let (badge, style) = process_badge(status);
            let shown = if let ProcessStatus::Running { .. } = status {
                "●"
            } else {
                badge.as_str()
            };
            row.text(shown, base.patch(style));
        }
        if let Some(question) = app
            .activities
            .get(&agent.id)
            .filter(|activity| activity.needs_input())
            .and_then(|activity| activity.attention.as_deref())
        {
            row.text(&format!("    {question}"), base.patch(theme::alert()));
        }
        if let Some(question) = &badge.follow_up {
            row.text(
                &format!("    {FOLLOW_UP_TAG} · {question}"),
                base.patch(theme::follow_up()),
            );
        }
        record.click(row_area, Command::Open(agent.id));
    }
    1 + app.workspace.agents.len() as u16
}

/// " PROJECTS", then each project's main checkout and its worktrees:
/// "   ~/code/app  master   ● app" / "     ↳ api       ~/code/app/.dispatcher/worktrees/api".
fn draw_projects(app: &App, area: Rect, buf: &mut Buffer, record: &mut FrameRecord) {
    let folders = app.project_folders();
    if folders.is_empty() {
        return;
    }
    let selected = match app.selected_overview_entry() {
        Some(OverviewEntry::Folder(index)) => Some(index),
        _ => None,
    };
    // A blank row, then the header.
    let header_y = area.y + 1;
    if header_y >= area.y + area.height {
        return;
    }
    RowWriter::new(buf, Rect::new(area.x, header_y, area.width, 1))
        .text(" PROJECTS", theme::muted());
    for (index, folder) in folders.iter().enumerate() {
        let y = header_y + 1 + index as u16;
        if y >= area.y + area.height {
            break;
        }
        let row_area = Rect {
            y,
            height: 1,
            ..area
        };
        let is_selected = selected == Some(index);
        let base = if is_selected {
            theme::selected()
        } else {
            Style::new()
        };
        let mut row = RowWriter::filled(buf, row_area, base);
        row.text(
            if is_selected { " › " } else { "   " },
            base.patch(theme::bright_bold()),
        );
        let name_style = base.patch(if is_selected {
            theme::bright_bold()
        } else {
            theme::text()
        });
        let branch = folder.branch.as_deref().unwrap_or_default();
        if folder.is_root {
            row.text(&display_path(&folder.path), name_style);
            row.text(&format!("  {branch}"), base.patch(theme::muted()));
        } else {
            row.text(&format!("  ↳ {branch}"), name_style);
            row.pad_to(DIRECTORY_COLUMN, base);
            // Worktrees inside the main checkout are shown from it: ".dispatcher/worktrees/api".
            let shown = match folder.path.strip_prefix(&folder.main) {
                Ok(inside) => inside.display().to_string(),
                Err(_) => display_path(&folder.path),
            };
            row.text(&shown, base.patch(theme::muted()));
        }
        if app.is_being_removed(folder) {
            row.text("  removing…", base.patch(theme::muted()));
        }
        if let Some(problem) = &folder.problem {
            row.text(&format!("  {problem}"), base.patch(theme::error()));
        }
        // The agents working in this folder: "● api".
        for item in app.items_in_folder(&folders, index) {
            let Some(agent) = app.workspace.agent(item) else {
                continue;
            };
            let (marker, marker_style) = agent_badge(app, item).marker();
            row.text("   ", base);
            row.text(&format!("{marker} "), base.patch(marker_style));
            row.text(&agent.name, base.patch(theme::text()));
        }
        record.click(row_area, Command::ReopenFolder(index));
    }
}

/// "TERMINALS  ● web-dev ↳ flaky-tests ×   ✕ storybook exit 1 ×        + terminal"
fn draw_terminals_strip(app: &App, area: Rect, buf: &mut Buffer, record: &mut FrameRecord) {
    let selected = app.selected_overview_item();
    let mut row = RowWriter::new(buf, area);
    row.text(" TERMINALS  ", theme::muted());
    if app.workspace.terminals.is_empty() {
        row.text("none", theme::muted());
    }
    for terminal in &app.workspace.terminals {
        let is_selected = selected == Some(terminal.id);
        let base = if is_selected {
            theme::selected()
        } else {
            Style::new()
        };
        // "● web-dev" while running, "✕ storybook exit 1" once ended (as in the design).
        let status = app.process_status(terminal.id);
        let (badge, status_style) = process_badge(status);
        let mut badge_words = badge.splitn(2, ' ');
        let glyph = badge_words.next().unwrap_or_default();
        let start = row.x();
        if is_selected {
            row.text("› ", base.patch(theme::bright_bold()));
        }
        row.text(&format!("{glyph} "), base.patch(status_style));
        row.text(
            &terminal.name,
            base.patch(if is_selected {
                theme::bright_bold()
            } else {
                theme::text()
            }),
        );
        if let ProcessStatus::Exited { .. } = status {
            row.text(
                &format!(" {}", badge_words.next().unwrap_or_default()),
                base.patch(status_style),
            );
        }
        let linked_name = terminal
            .linked_agent
            .and_then(|agent| app.workspace.agent(agent))
            .map(|agent| agent.name.as_str());
        match linked_name {
            Some(name) => row.text(&format!(" ↳ {name}"), base.patch(theme::muted())),
            None => row.text(" not linked", base.patch(theme::muted())),
        };
        let label_area = Rect::new(start, area.y, row.x() - start, 1);
        record.click(label_area, Command::Open(terminal.id));
        let close = row.text(" × ", base.patch(theme::muted()));
        record.click(close, Command::Close(terminal.id));
        row.text("  ", Style::new());
    }
    let button = "+ terminal ";
    row.align_right(text_width(button));
    let area = row.text(button, theme::text());
    record.click(area, Command::NewTerminal);
}
