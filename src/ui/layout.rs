//! Where everything goes on screen. The same functions size the PTYs, so a
//! program's terminal is always exactly the size of the pane that shows it.

use ratatui::layout::Rect;

/// The linked terminal takes about 3/8 of the width (440 of 1200 px in the design).
const SIDE_PANE_SHARE: (u32, u32) = (3, 8);
const SIDE_PANE_MIN_COLUMNS: u16 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenAreas {
    pub tab_bar: Rect,
    pub body: Rect,
    /// Key hints, notices or the prompt bar.
    pub bottom_bar: Rect,
}

pub fn screen_areas(screen: Rect) -> ScreenAreas {
    let tab_bar = Rect { height: screen.height.min(1), ..screen };
    let bottom_height = u16::from(screen.height >= 2);
    let body_height = screen.height.saturating_sub(tab_bar.height + bottom_height);
    let body = Rect { y: screen.y + tab_bar.height, height: body_height, ..screen };
    let bottom_bar = Rect { y: body.y + body.height, height: bottom_height, ..screen };
    ScreenAreas { tab_bar, body, bottom_bar }
}

/// An agent view (main pane, plus the linked terminal on the side) or a
/// standalone terminal view (main pane only). Each pane has a one-row header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneAreas {
    pub main_header: Rect,
    pub main: Rect,
    pub side: Option<SideAreas>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SideAreas {
    pub divider: Rect,
    pub header: Rect,
    pub pane: Rect,
}

pub fn pane_areas(body: Rect, with_side: bool) -> PaneAreas {
    let side_columns = if with_side { side_width(body.width) } else { 0 };
    let divider_columns = u16::from(side_columns > 0);
    let main_width = body.width.saturating_sub(side_columns + divider_columns);
    let (main_header, main) = header_and_pane(Rect { width: main_width, ..body });
    let side = (side_columns > 0).then(|| {
        let divider = Rect { x: body.x + main_width, width: divider_columns, ..body };
        let (header, pane) = header_and_pane(Rect { x: divider.x + divider_columns, width: side_columns, ..body });
        SideAreas { divider, header, pane }
    });
    PaneAreas { main_header, main, side }
}

fn side_width(total: u16) -> u16 {
    let share = (u32::from(total) * SIDE_PANE_SHARE.0 / SIDE_PANE_SHARE.1) as u16;
    share.max(SIDE_PANE_MIN_COLUMNS).min(total / 2)
}

fn header_and_pane(column: Rect) -> (Rect, Rect) {
    let header = Rect { height: column.height.min(1), ..column };
    let pane = Rect { y: column.y + header.height, height: column.height.saturating_sub(header.height), ..column };
    (header, pane)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverviewAreas {
    pub agents: Rect,
    pub terminals_strip: Rect,
}

pub fn overview_areas(body: Rect) -> OverviewAreas {
    let strip_height = body.height.min(1);
    let agents = Rect { height: body.height - strip_height, ..body };
    let terminals_strip = Rect { y: agents.y + agents.height, height: strip_height, ..body };
    OverviewAreas { agents, terminals_strip }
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
    fn side_pane_takes_three_eighths_plus_a_divider() {
        let areas = pane_areas(Rect::new(0, 1, 160, 46), true);
        let side = areas.side.unwrap();
        assert_eq!(side.pane.width, 60);
        assert_eq!(side.divider, Rect::new(99, 1, 1, 46));
        assert_eq!(areas.main, Rect::new(0, 2, 99, 45));
        assert_eq!(side.pane, Rect::new(100, 2, 60, 45));
        assert_eq!(areas.main.width + side.divider.width + side.pane.width, 160);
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
