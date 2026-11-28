//! Where everything goes on screen. The same functions size the PTYs, so a
//! program's terminal is always exactly the size of the pane that shows it.

use ratatui::layout::Rect;

/// The linked shells take about 3/8 of the width (440 of 1200 px in the design).
const SIDE_PANE_SHARE: (u32, u32) = (3, 8);
const SIDE_PANE_MIN_COLUMNS: u16 = 20;
/// A collapsed shell shows its header and this many of its last lines (as in the canvas).
const COLLAPSED_LINES: u16 = 4;
/// Collapsed shells drop to a bare header rather than squeeze the expanded one below this.
const MIN_EXPANDED_ROWS: u16 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenAreas {
    pub tab_bar: Rect,
    pub body: Rect,
    /// Key hints, notices or the prompt bar.
    pub bottom_bar: Rect,
}

pub fn screen_areas(screen: Rect) -> ScreenAreas {
    let tab_bar = Rect {
        height: screen.height.min(1),
        ..screen
    };
    let bottom_height = u16::from(screen.height >= 2);
    let body_height = screen.height.saturating_sub(tab_bar.height + bottom_height);
    let body = Rect {
        y: screen.y + tab_bar.height,
        height: body_height,
        ..screen
    };
    let bottom_bar = Rect {
        y: body.y + body.height,
        height: bottom_height,
        ..screen
    };
    ScreenAreas {
        tab_bar,
        body,
        bottom_bar,
    }
}

/// An agent view (main pane, plus its shells in a side column) or a standalone
/// terminal view (main pane only). The main pane has a one-row header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneAreas {
    pub main_header: Rect,
    pub main: Rect,
    pub side: Option<SideColumn>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SideColumn {
    pub divider: Rect,
    pub column: Rect,
}

pub fn pane_areas(body: Rect, with_side: bool) -> PaneAreas {
    let side_columns = if with_side { side_width(body.width) } else { 0 };
    let divider_columns = u16::from(side_columns > 0);
    let main_width = body.width.saturating_sub(side_columns + divider_columns);
    let (main_header, main) = header_and_pane(Rect {
        width: main_width,
        ..body
    });
    let side = (side_columns > 0).then(|| {
        let divider = Rect {
            x: body.x + main_width,
            width: divider_columns,
            ..body
        };
        let column = Rect {
            x: divider.x + divider_columns,
            width: side_columns,
            ..body
        };
        SideColumn { divider, column }
    });
    PaneAreas {
        main_header,
        main,
        side,
    }
}

/// One shell's place in the side column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellSlot {
    pub header: Rect,
    pub body: Rect,
    pub expanded: bool,
}

/// The side column as an accordion: one expanded shell takes the free height,
/// the others collapse to a header plus their last lines, and the
/// "+ terminal next to …" button sits at the bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideStack {
    /// In creation order, top to bottom.
    pub slots: Vec<ShellSlot>,
    pub add_button: Rect,
}

pub fn side_stack(column: Rect, shells: usize, expanded: usize) -> SideStack {
    let button_height = column.height.min(1);
    let add_button = Rect {
        y: column.y + column.height - button_height,
        height: button_height,
        ..column
    };
    let collapsed_rows = collapsed_slot_rows(column.height, shells);
    let expanded_rows = expanded_slot_rows(column.height, shells, collapsed_rows);
    let mut y = column.y;
    let bottom = add_button.y;
    let slots = (0..shells)
        .map(|index| {
            let is_expanded = index == expanded;
            let wanted = if is_expanded {
                expanded_rows
            } else {
                collapsed_rows
            };
            let rows = wanted.min(bottom - y);
            let (header, body) = header_and_pane(Rect {
                y,
                height: rows,
                ..column
            });
            y += rows;
            ShellSlot {
                header,
                body,
                expanded: is_expanded,
            }
        })
        .collect();
    SideStack { slots, add_button }
}

/// (columns, lines) every shell of an agent keeps its PTY at: the expanded
/// slot's body. It doesn't depend on which shell is expanded, so moving focus never resizes.
pub fn shell_pane_size(column: Rect, shells: usize) -> (u16, u16) {
    let collapsed_rows = collapsed_slot_rows(column.height, shells);
    let expanded_rows = expanded_slot_rows(column.height, shells, collapsed_rows);
    (column.width, expanded_rows.saturating_sub(1))
}

/// Header + last lines, or a bare header when the column is too short for that.
fn collapsed_slot_rows(column_height: u16, shells: usize) -> u16 {
    let others = shells.saturating_sub(1) as u16;
    let full = 1 + COLLAPSED_LINES;
    let room_for_full = column_height.saturating_sub(1 + MIN_EXPANDED_ROWS) >= others * full;
    if room_for_full { full } else { 1 }
}

fn expanded_slot_rows(column_height: u16, shells: usize, collapsed_rows: u16) -> u16 {
    let others = shells.saturating_sub(1) as u16;
    column_height
        .saturating_sub(1)
        .saturating_sub(others * collapsed_rows)
}

fn side_width(total: u16) -> u16 {
    let share = (u32::from(total) * SIDE_PANE_SHARE.0 / SIDE_PANE_SHARE.1) as u16;
    share.max(SIDE_PANE_MIN_COLUMNS).min(total / 2)
}

fn header_and_pane(column: Rect) -> (Rect, Rect) {
    let header = Rect {
        height: column.height.min(1),
        ..column
    };
    let pane = Rect {
        y: column.y + header.height,
        height: column.height.saturating_sub(header.height),
        ..column
    };
    (header, pane)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverviewAreas {
    pub agents: Rect,
    pub terminals_strip: Rect,
}

pub fn overview_areas(body: Rect) -> OverviewAreas {
    let strip_height = body.height.min(1);
    let agents = Rect {
        height: body.height - strip_height,
        ..body
    };
    let terminals_strip = Rect {
        y: agents.y + agents.height,
        height: strip_height,
        ..body
    };
    OverviewAreas {
        agents,
        terminals_strip,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_rows_add_up() {
        let areas = screen_areas(Rect::new(0, 0, 160, 48));
        assert_eq!(areas.tab_bar, Rect::new(0, 0, 160, 1));
        assert_eq!(areas.body, Rect::new(0, 1, 160, 46));
        assert_eq!(areas.bottom_bar, Rect::new(0, 47, 160, 1));
    }

    #[test]
    fn side_column_takes_three_eighths_plus_a_divider() {
        let areas = pane_areas(Rect::new(0, 1, 160, 46), true);
        let side = areas.side.unwrap();
        assert_eq!(side.column, Rect::new(100, 1, 60, 46));
        assert_eq!(side.divider, Rect::new(99, 1, 1, 46));
        assert_eq!(areas.main, Rect::new(0, 2, 99, 45));
        assert_eq!(
            areas.main.width + side.divider.width + side.column.width,
            160
        );
    }

    /// The side column of a 160×48 screen (46 rows under the tab bar, above the key bar).
    fn side_column_160x48() -> Rect {
        pane_areas(screen_areas(Rect::new(0, 0, 160, 48)).body, true)
            .side
            .unwrap()
            .column
    }

    #[test]
    fn one_shell_takes_the_column_except_the_button_row() {
        let column = side_column_160x48();
        let stack = side_stack(column, 1, 0);
        assert_eq!(stack.slots[0].header, Rect::new(100, 1, 60, 1));
        assert_eq!(stack.slots[0].body, Rect::new(100, 2, 60, 44));
        assert_eq!(stack.add_button, Rect::new(100, 46, 60, 1));
        assert_eq!(shell_pane_size(column, 1), (60, 44));
    }

    #[test]
    fn three_shells_collapse_two_and_keep_the_expanded_size() {
        let column = side_column_160x48();
        // 46 rows - 1 button - 2 collapsed blocks of 5 = 35 for the expanded slot: 1 header + 34.
        let size = shell_pane_size(column, 3);
        assert_eq!(size, (60, 34));
        for expanded in 0..3 {
            let stack = side_stack(column, 3, expanded);
            let slot = stack.slots[expanded];
            assert!(slot.expanded);
            assert_eq!((slot.body.width, slot.body.height), size);
            let collapsed: Vec<u16> = stack
                .slots
                .iter()
                .filter(|slot| !slot.expanded)
                .map(|slot| slot.header.height + slot.body.height)
                .collect();
            assert_eq!(collapsed, vec![5, 5]);
        }
    }

    #[test]
    fn a_short_column_collapses_shells_to_headers_without_underflow() {
        let column = Rect::new(100, 1, 60, 12);
        let stack = side_stack(column, 4, 0);
        let collapsed: Vec<u16> = stack.slots[1..]
            .iter()
            .map(|slot| slot.header.height + slot.body.height)
            .collect();
        assert_eq!(collapsed, vec![1, 1, 1]);
        assert_eq!(shell_pane_size(column, 4), (60, 7));
        let tiny = side_stack(Rect::new(0, 0, 20, 2), 5, 2);
        assert!(
            tiny.slots
                .iter()
                .all(|slot| slot.header.y + slot.header.height + slot.body.height <= 2)
        );
    }

    #[test]
    fn without_a_side_pane_the_main_pane_is_full_width() {
        let areas = pane_areas(Rect::new(0, 1, 100, 30), false);
        assert_eq!(areas.side, None);
        assert_eq!(areas.main, Rect::new(0, 2, 100, 29));
    }

    #[test]
    fn tiny_screens_do_not_underflow() {
        let areas = screen_areas(Rect::new(0, 0, 10, 1));
        assert_eq!(areas.body.height, 0);
        let panes = pane_areas(areas.body, true);
        assert_eq!(panes.main.height, 0);
    }
}
