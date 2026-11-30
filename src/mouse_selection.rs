//! Dispatcher's own text selection, for panes whose program didn't ask for the
//! mouse (shells, less). Built on alacritty_terminal's selection: it keeps the
//! selection on its text while output scrolls, drops it when that text is
//! overwritten, and turns it into a string (soft-wrapped lines joined, wide
//! characters whole).

use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::viewport_to_point;
use ratatui::layout::Position;

/// Presses this close together, on the same cell, make a double or triple click.
const MULTI_CLICK_WINDOW: Duration = Duration::from_millis(500);

/// Counts quick presses on the same cell: one selects by character, two by word,
/// three by line. A fourth starts over.
#[derive(Default)]
pub struct ClickCounter {
    last: Option<(Instant, Position, SelectionType)>,
}

impl ClickCounter {
    /// `position` is the screen cell pressed.
    pub fn press(&mut self, position: Position, now: Instant) -> SelectionType {
        let kind = match self.last {
            Some((at, last_position, last_kind))
                if last_position == position
                    && now.saturating_duration_since(at) <= MULTI_CLICK_WINDOW =>
            {
                match last_kind {
                    SelectionType::Simple => SelectionType::Semantic,
                    SelectionType::Semantic => SelectionType::Lines,
                    _ => SelectionType::Simple,
                }
            }
            _ => SelectionType::Simple,
        };
        self.last = Some((now, position, kind));
        kind
    }
}

/// The grid point at `cell` (relative to the pane) as the pane shows it now,
/// scrolled back or not.
pub fn grid_point<T>(term: &Term<T>, cell: Position) -> Point {
    let line = usize::from(cell.y).min(term.screen_lines().saturating_sub(1));
    let column = usize::from(cell.x).min(term.columns().saturating_sub(1));
    viewport_to_point(
        term.grid().display_offset(),
        Point::new(line, Column(column)),
    )
}

/// Starts a selection at `point`, replacing any other in this terminal. A word
/// or line is selected at once. A single click selects nothing until it moves:
/// a character selection whose two ends are the same anchor is empty.
pub fn start_selection<T>(term: &mut Term<T>, point: Point, kind: SelectionType) {
    term.selection = Some(Selection::new(kind, point, Side::Left));
}

/// Moves the selection's moving end to `point`. Both end cells are always
/// included, whichever way the drag goes. The press end is wherever alacritty
/// has kept it while output scrolled, so new output doesn't make the selection
/// jump. A selection that is gone (its text was overwritten, or a key cleared
/// it) stays gone.
pub fn extend_selection<T>(term: &mut Term<T>, point: Point) {
    if let Some(selection) = &mut term.selection {
        selection.update(point, Side::Left);
        selection.include_all();
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::grid::Scroll;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;

    fn terminal_with_output(columns: usize, lines: usize, output: &str) -> Term<VoidListener> {
        let mut term = Term::new(
            Config::default(),
            &TermSize::new(columns, lines),
            VoidListener,
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, output.as_bytes());
        term
    }

    /// Presses at `from`, drags through `through` and returns the selected text.
    /// Cells are (column, line) within the pane.
    fn drag(
        term: &mut Term<VoidListener>,
        kind: SelectionType,
        from: (u16, u16),
        through: &[(u16, u16)],
    ) -> Option<String> {
        let cell = |(x, y): (u16, u16)| Position::new(x, y);
        let press = grid_point(term, cell(from));
        start_selection(term, press, kind);
        for &to in through {
            let point = grid_point(term, cell(to));
            extend_selection(term, point);
        }
        term.selection_to_string()
    }

    #[test]
    fn a_drag_includes_both_end_cells_in_either_direction() {
        let mut term = terminal_with_output(40, 5, "alpha beta gamma");
        let forward = drag(&mut term, SelectionType::Simple, (6, 0), &[(9, 0), (15, 0)]);
        assert_eq!(forward.as_deref(), Some("beta gamma"));
        let backward = drag(
            &mut term,
            SelectionType::Simple,
            (15, 0),
            &[(12, 0), (6, 0)],
        );
        assert_eq!(backward.as_deref(), Some("beta gamma"));
    }

    #[test]
    fn crossing_the_press_point_flips_the_selection_around_it() {
        let mut term = terminal_with_output(40, 5, "alpha beta gamma");
        let text = drag(&mut term, SelectionType::Simple, (9, 0), &[(13, 0), (3, 0)]);
        assert_eq!(text.as_deref(), Some("ha beta"));
    }

    #[test]
    fn output_arriving_mid_drag_does_not_move_the_press_end() {
        let mut term = terminal_with_output(20, 5, "l1\r\nl2\r\nl3\r\nl4\r\nl5");
        let press = grid_point(&term, Position::new(0, 2));
        start_selection(&mut term, press, SelectionType::Simple);
        // Two new lines scroll "l3" from the screen's third line to its first.
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"\r\nl6\r\nl7");
        let point = grid_point(&term, Position::new(1, 2));
        extend_selection(&mut term, point);
        assert_eq!(term.selection_to_string().as_deref(), Some("l3\nl4\nl5"));
    }

    #[test]
    fn a_selection_cleared_mid_drag_stays_cleared() {
        let mut term = terminal_with_output(40, 5, "alpha beta gamma");
        let press = grid_point(&term, Position::new(6, 0));
        start_selection(&mut term, press, SelectionType::Simple);
        term.selection = None;
        let point = grid_point(&term, Position::new(15, 0));
        extend_selection(&mut term, point);
        assert_eq!(term.selection_to_string(), None);
    }

    #[test]
    fn a_single_click_selects_nothing() {
        let mut term = terminal_with_output(40, 5, "alpha beta gamma");
        assert_eq!(drag(&mut term, SelectionType::Simple, (6, 0), &[]), None);
    }

    #[test]
    fn rows_are_joined_with_newlines_but_wrapped_lines_are_not() {
        let mut term = terminal_with_output(40, 5, "alpha beta gamma\r\ncafé ✓ end");
        let text = drag(&mut term, SelectionType::Simple, (6, 0), &[(3, 1)]);
        assert_eq!(text.as_deref(), Some("beta gamma\ncafé"));

        let mut term = terminal_with_output(10, 5, &"W".repeat(15));
        let text = drag(&mut term, SelectionType::Simple, (0, 0), &[(4, 1)]);
        assert_eq!(text, Some("W".repeat(15)));
    }

    #[test]
    fn double_and_triple_clicks_select_a_word_and_a_line() {
        let mut term = terminal_with_output(40, 5, "alpha beta gamma");
        let word = drag(&mut term, SelectionType::Semantic, (12, 0), &[]);
        assert_eq!(word.as_deref(), Some("gamma"));
        let words = drag(&mut term, SelectionType::Semantic, (12, 0), &[(7, 0)]);
        assert_eq!(words.as_deref(), Some("beta gamma"));
        let line = drag(&mut term, SelectionType::Lines, (12, 0), &[]);
        assert_eq!(line.as_deref(), Some("alpha beta gamma\n"));
    }

    #[test]
    fn a_pane_scrolled_back_selects_the_lines_it_shows() {
        let output: Vec<String> = (1..=30).map(|n| n.to_string()).collect();
        let mut term = terminal_with_output(20, 5, &output.join("\r\n"));
        term.scroll_display(Scroll::Delta(10));
        // The view now starts 10 lines above the live screen's top line, "26".
        let text = drag(&mut term, SelectionType::Simple, (0, 0), &[(1, 1)]);
        assert_eq!(text.as_deref(), Some("16\n17"));
    }

    #[test]
    fn a_cell_past_the_terminal_edge_is_kept_inside_it() {
        let term = terminal_with_output(20, 5, "");
        let point = grid_point(&term, Position::new(500, 500));
        assert_eq!(
            point,
            Point::new(alacritty_terminal::index::Line(4), Column(19))
        );
    }

    #[test]
    fn quick_presses_on_one_cell_count_up_to_three_then_start_over() {
        let mut clicks = ClickCounter::default();
        let cell = Position::new(3, 4);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(clicks.press(cell, at(0)), SelectionType::Simple);
        assert_eq!(clicks.press(cell, at(200)), SelectionType::Semantic);
        assert_eq!(clicks.press(cell, at(400)), SelectionType::Lines);
        assert_eq!(clicks.press(cell, at(600)), SelectionType::Simple);
        // Too slow, or on another cell: a new single click.
        assert_eq!(clicks.press(cell, at(1200)), SelectionType::Simple);
        assert_eq!(
            clicks.press(Position::new(4, 4), at(1300)),
            SelectionType::Simple
        );
    }
}
