//! Drawing. Every frame is drawn from the app state, and the clickable areas
//! and pane positions are recorded so mouse events can be mapped back.

pub mod format;
pub mod layout;
pub mod theme;

mod bars;
mod overview;
mod panes;
mod status;

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::Span;

use crate::app::{App, Command, View};
use crate::terminal_view::CursorPlacement;
use crate::workspace::ItemId;

#[derive(Clone, Copy, Debug)]
pub struct ClickTarget {
    pub area: Rect,
    pub command: Command,
}

/// Where a program's terminal is drawn, for routing the mouse.
#[derive(Clone, Copy, Debug)]
pub struct PaneRegion {
    pub area: Rect,
    pub item: ItemId,
}

impl PaneRegion {
    /// The pane's cell under `position`, relative to the pane. A position outside
    /// the pane is moved onto its nearest edge, so a drag that leaves the pane
    /// keeps going along it, as in tmux.
    pub fn cell_at(&self, position: Position) -> Position {
        Position::new(
            position
                .x
                .saturating_sub(self.area.x)
                .min(self.area.width.saturating_sub(1)),
            position
                .y
                .saturating_sub(self.area.y)
                .min(self.area.height.saturating_sub(1)),
        )
    }
}

#[derive(Default)]
pub struct FrameRecord {
    pub clicks: Vec<ClickTarget>,
    pub panes: Vec<PaneRegion>,
    pub cursor: Option<CursorPlacement>,
}

impl FrameRecord {
    pub fn click(&mut self, area: Rect, command: Command) {
        if area.width > 0 && area.height > 0 {
            self.clicks.push(ClickTarget { area, command });
        }
    }
}

pub fn draw(app: &App, frame: &mut Frame) -> FrameRecord {
    let mut record = FrameRecord::default();
    let areas = layout::screen_areas(frame.area());
    let buf = frame.buffer_mut();
    bars::draw_tab_bar(app, areas.tab_bar, buf, &mut record);
    match app.view {
        View::Overview => overview::draw(app, areas.body, buf, &mut record),
        View::Agent { agent, .. } => {
            panes::draw_agent_view(app, agent, areas.body, buf, &mut record)
        }
        View::Terminal { terminal } => {
            panes::draw_terminal_view(app, terminal, areas.body, buf, &mut record)
        }
    }
    match &app.prompt {
        Some(prompt) => bars::draw_prompt_bar(app, prompt, areas.bottom_bar, buf, &mut record),
        None => bars::draw_key_bar(app, areas.bottom_bar, buf, &mut record),
    }
    record
}

/// Writes text left to right along one row, clipping at the row's end.
pub struct RowWriter<'a> {
    buf: &'a mut Buffer,
    row: Rect,
    x: u16,
}

impl<'a> RowWriter<'a> {
    pub fn new(buf: &'a mut Buffer, row: Rect) -> Self {
        Self { buf, row, x: row.x }
    }

    /// Fills the whole row with `style` first (for panel backgrounds).
    pub fn filled(buf: &'a mut Buffer, row: Rect, style: Style) -> Self {
        buf.set_style(row, style);
        Self::new(buf, row)
    }

    /// Writes `text` and returns the area it covers (empty when clipped away).
    pub fn text(&mut self, text: &str, style: Style) -> Rect {
        let right = self.row.x + self.row.width;
        if self.row.height == 0 || self.x >= right {
            return Rect::new(self.x.min(right), self.row.y, 0, 0);
        }
        let (end_x, _) =
            self.buf
                .set_stringn(self.x, self.row.y, text, usize::from(right - self.x), style);
        let area = Rect::new(self.x, self.row.y, end_x - self.x, 1);
        self.x = end_x;
        area
    }

    /// Moves to where `width` columns end flush with the row's right edge.
    pub fn align_right(&mut self, width: u16) {
        let right = self.row.x + self.row.width;
        self.x = self.x.max(right.saturating_sub(width));
    }

    /// Pads with spaces up to `column` (relative to the row start).
    pub fn pad_to(&mut self, column: u16, style: Style) {
        let target = self.row.x + column;
        if target > self.x {
            let spaces = " ".repeat(usize::from(target - self.x));
            self.text(&spaces, style);
        }
    }

    pub fn x(&self) -> u16 {
        self.x
    }

    pub fn y(&self) -> u16 {
        self.row.y
    }
}

pub fn text_width(text: &str) -> u16 {
    Span::raw(text).width() as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_outside_the_pane_maps_to_its_nearest_edge() {
        let pane = PaneRegion {
            area: Rect::new(100, 2, 60, 20),
            item: 1,
        };
        assert_eq!(pane.cell_at(Position::new(107, 2)), Position::new(7, 0));
        assert_eq!(pane.cell_at(Position::new(3, 0)), Position::new(0, 0));
        assert_eq!(pane.cell_at(Position::new(400, 400)), Position::new(59, 19));
    }
}
