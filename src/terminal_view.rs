//! Draws an emulated terminal's visible grid into a ratatui buffer.

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::term::cell::{Cell as GridCell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color as GridColor, CursorShape, NamedColor};
use crossterm::cursor::SetCursorStyle;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

/// Where the focused program wants the cursor, and how it should look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorPlacement {
    pub position: Position,
    pub style: SetCursorStyle,
}

/// Draws the terminal's current view into `area`. Returns the cursor placement
/// when the program shows a cursor inside the visible area.
pub fn render_terminal<T: EventListener>(
    term: &Term<T>,
    area: Rect,
    buf: &mut Buffer,
) -> Option<CursorPlacement> {
    draw_screen_rows(term, area, buf, 0);
    let content = term.renderable_content();
    let cursor = content.cursor;
    let row = cursor.point.line.0 + content.display_offset as i32;
    let column = cursor.point.column.0 as u16;
    let visible = cursor.shape != CursorShape::Hidden
        && row >= 0
        && (row as u16) < area.height
        && column < area.width;
    visible.then(|| CursorPlacement {
        position: Position::new(area.x + column, area.y + row as u16),
        style: cursor_style(cursor.shape, term.cursor_style().blinking),
    })
}

/// Draws only the newest output: the last `area.height` rows of the screen,
/// ending at its last non-blank row. Used for collapsed shells; no cursor.
pub fn render_terminal_tail<T: EventListener>(term: &Term<T>, area: Rect, buf: &mut Buffer) {
    let last_row = last_content_row(term);
    let first_row = (last_row + 1 - i32::from(area.height)).max(0);
    draw_screen_rows(term, area, buf, first_row);
}

/// Draws screen rows `first_row..first_row + area.height` into `area`.
fn draw_screen_rows<T: EventListener>(
    term: &Term<T>,
    area: Rect,
    buf: &mut Buffer,
    first_row: i32,
) {
    let content = term.renderable_content();
    let display_offset = content.display_offset as i32;
    let colors = content.colors;
    let (cursor, selection) = (content.cursor, content.selection);
    for indexed in content.display_iter {
        let row = indexed.point.line.0 + display_offset - first_row;
        let column = indexed.point.column.0;
        if row < 0 || row as u16 >= area.height || column as u16 >= area.width {
            continue;
        }
        let grid_cell = indexed.cell;
        if grid_cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            // The wide character to the left already covers this cell.
            continue;
        }
        let Some(cell) = buf.cell_mut((area.x + column as u16, area.y + row as u16)) else {
            continue;
        };
        let selected = selection
            .is_some_and(|selection| selection.contains_cell(&indexed, cursor.point, cursor.shape));
        cell.set_symbol(&cell_symbol(grid_cell));
        cell.set_style(cell_style(grid_cell, colors, selected));
    }
}

/// The lowest screen row with any text on it, or the cursor's row on a blank screen.
fn last_content_row<T: EventListener>(term: &Term<T>) -> i32 {
    let content = term.renderable_content();
    let display_offset = content.display_offset as i32;
    let cursor_row = content.cursor.point.line.0 + display_offset;
    content
        .display_iter
        .filter(|indexed| !matches!(indexed.cell.c, ' ' | '\0'))
        .map(|indexed| indexed.point.line.0 + display_offset)
        .max()
        .unwrap_or(cursor_row)
        .max(0)
}

fn cell_symbol(cell: &GridCell) -> String {
    if cell
        .flags
        .intersects(Flags::HIDDEN | Flags::LEADING_WIDE_CHAR_SPACER)
    {
        return " ".to_string();
    }
    let mut symbol = String::new();
    // alacritty keeps a literal tab in the cell where a tab started (so copied
    // text keeps it). Sent to the host as-is, a tab moves the cursor without erasing.
    symbol.push(if matches!(cell.c, '\0' | '\t') {
        ' '
    } else {
        cell.c
    });
    if let Some(zero_width) = cell.zerowidth() {
        symbol.extend(zero_width);
    }
    symbol
}

/// A `selected` cell is drawn in reverse video; one that was already reversed
/// is drawn normally, as in iTerm2.
fn cell_style(cell: &GridCell, colors: &Colors, selected: bool) -> Style {
    let mut modifiers = Modifier::empty();
    let flag_modifiers = [
        (Flags::BOLD, Modifier::BOLD),
        (Flags::DIM, Modifier::DIM),
        (Flags::ITALIC, Modifier::ITALIC),
        (Flags::ALL_UNDERLINES, Modifier::UNDERLINED),
        (Flags::INVERSE, Modifier::REVERSED),
        (Flags::HIDDEN, Modifier::HIDDEN),
        (Flags::STRIKEOUT, Modifier::CROSSED_OUT),
    ];
    for (flag, modifier) in flag_modifiers {
        if cell.flags.intersects(flag) {
            modifiers |= modifier;
        }
    }
    if selected {
        modifiers.toggle(Modifier::REVERSED);
    }
    Style::default()
        .fg(to_host_color(cell.fg, colors))
        .bg(to_host_color(cell.bg, colors))
        .add_modifier(modifiers)
}

/// Maps an emulator color to what we tell iTerm2 to draw. Palette colors stay
/// palette references so the host theme shows through, unless the program
/// redefined that palette entry itself (OSC 4/10/11).
fn to_host_color(color: GridColor, colors: &Colors) -> Color {
    match color {
        GridColor::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        GridColor::Indexed(index) => palette_color(index, colors),
        GridColor::Named(named) => match named as usize {
            index @ 0..=15 => palette_color(index as u8, colors),
            _ => match named {
                NamedColor::DimBlack => Color::Indexed(0),
                NamedColor::DimRed => Color::Indexed(1),
                NamedColor::DimGreen => Color::Indexed(2),
                NamedColor::DimYellow => Color::Indexed(3),
                NamedColor::DimBlue => Color::Indexed(4),
                NamedColor::DimMagenta => Color::Indexed(5),
                NamedColor::DimCyan => Color::Indexed(6),
                NamedColor::DimWhite => Color::Indexed(7),
                // Foreground, background, cursor and their variants: use the host's defaults,
                // unless the program set them explicitly.
                other => match colors[other] {
                    Some(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
                    None => Color::Reset,
                },
            },
        },
    }
}

fn palette_color(index: u8, colors: &Colors) -> Color {
    match colors[index as usize] {
        Some(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        None => Color::Indexed(index),
    }
}

fn cursor_style(shape: CursorShape, blinking: bool) -> SetCursorStyle {
    match (shape, blinking) {
        (CursorShape::Beam, true) => SetCursorStyle::BlinkingBar,
        (CursorShape::Beam, false) => SetCursorStyle::SteadyBar,
        (CursorShape::Underline, true) => SetCursorStyle::BlinkingUnderScore,
        (CursorShape::Underline, false) => SetCursorStyle::SteadyUnderScore,
        (_, true) => SetCursorStyle::BlinkingBlock,
        (_, false) => SetCursorStyle::SteadyBlock,
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;

    fn terminal_with_output(output: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(40, 10), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, output.as_bytes());
        term
    }

    fn rows(buf: &Buffer, area: Rect) -> Vec<String> {
        (area.y..area.y + area.height)
            .map(|y| {
                (area.x..area.x + area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn the_tail_shows_the_newest_lines() {
        let term = terminal_with_output("one\r\ntwo\r\nthree\r\nfour\r\nfive");
        let area = Rect::new(0, 0, 20, 2);
        let mut buf = Buffer::empty(area);
        render_terminal_tail(&term, area, &mut buf);
        assert_eq!(rows(&buf, area), vec!["four", "five"]);
    }

    #[test]
    fn a_short_tail_is_not_padded_with_stale_rows() {
        let term = terminal_with_output("$ ls /nope\r\nls: /nope: No such file\r\n");
        let area = Rect::new(0, 0, 30, 4);
        let mut buf = Buffer::empty(area);
        render_terminal_tail(&term, area, &mut buf);
        assert_eq!(
            rows(&buf, area),
            vec!["$ ls /nope", "ls: /nope: No such file", "", ""]
        );
    }

    #[test]
    fn tabs_are_drawn_as_spaces_not_sent_to_the_host() {
        let term = terminal_with_output("old text\r\n\tX");
        let area = Rect::new(0, 0, 20, 2);
        let mut buf = Buffer::empty(area);
        render_terminal(&term, area, &mut buf);
        assert!(
            buf.content()
                .iter()
                .all(|cell| !cell.symbol().contains('\t'))
        );
        assert_eq!(rows(&buf, area), vec!["old text", "        X"]);
    }

    #[test]
    fn selected_cells_are_drawn_in_reverse_video() {
        use alacritty_terminal::index::{Column, Line, Point, Side};
        use alacritty_terminal::selection::{Selection, SelectionType};

        // "ok" is reversed by the program itself.
        let mut term = terminal_with_output("ab \x1b[7mok\x1b[0m");
        let mut selection = Selection::new(
            SelectionType::Simple,
            Point::new(Line(0), Column(1)),
            Side::Left,
        );
        selection.update(Point::new(Line(0), Column(3)), Side::Right);
        term.selection = Some(selection);
        let area = Rect::new(0, 0, 10, 1);
        let mut buf = Buffer::empty(area);
        render_terminal(&term, area, &mut buf);
        let reversed: Vec<bool> = (0..5)
            .map(|x| buf[(x, 0)].modifier.contains(Modifier::REVERSED))
            .collect();
        // a: not selected; "b " selected; "o" selected and already reversed, so
        // it shows normal; "k" reversed by the program, not selected.
        assert_eq!(reversed, vec![false, true, true, false, true]);
    }

    #[test]
    fn named_ansi_colors_stay_palette_references() {
        let colors = Colors::default();
        assert_eq!(
            to_host_color(GridColor::Named(NamedColor::Red), &colors),
            Color::Indexed(1)
        );
        assert_eq!(
            to_host_color(GridColor::Named(NamedColor::BrightWhite), &colors),
            Color::Indexed(15)
        );
        assert_eq!(
            to_host_color(GridColor::Named(NamedColor::Foreground), &colors),
            Color::Reset
        );
        assert_eq!(
            to_host_color(GridColor::Named(NamedColor::Background), &colors),
            Color::Reset
        );
        assert_eq!(
            to_host_color(GridColor::Indexed(208), &colors),
            Color::Indexed(208)
        );
    }

    #[test]
    fn colors_redefined_by_the_program_win() {
        let mut colors = Colors::default();
        colors[NamedColor::Background] =
            Some(alacritty_terminal::vte::ansi::Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(
            to_host_color(GridColor::Named(NamedColor::Background), &colors),
            Color::Rgb(1, 2, 3)
        );
    }
}
