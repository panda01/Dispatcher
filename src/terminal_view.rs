//! Draws an emulated terminal's visible grid into a ratatui buffer.

use alacritty_terminal::term::cell::{Cell as GridCell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color as GridColor, CursorShape, NamedColor};
use crossterm::cursor::SetCursorStyle;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use crate::pty_session::EmulatedTerminal;

/// Where the focused program wants the cursor, and how it should look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorPlacement {
    pub position: Position,
    pub style: SetCursorStyle,
}

/// Draws the terminal's current view into `area`. Returns the cursor placement
/// when the program shows a cursor inside the visible area.
pub fn render_terminal(term: &EmulatedTerminal, area: Rect, buf: &mut Buffer) -> Option<CursorPlacement> {
    let content = term.renderable_content();
    let display_offset = content.display_offset as i32;
    let colors = content.colors;

    for indexed in content.display_iter {
        let row = indexed.point.line.0 + display_offset;
        let column = indexed.point.column.0;
        if row < 0 || row as u16 >= area.height || column as u16 >= area.width {
            continue;
        }
        let grid_cell = indexed.cell;
        if grid_cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            // The wide character to the left already covers this cell.
            continue;
        }
        let Some(cell) = buf.cell_mut((area.x + column as u16, area.y + row as u16)) else { continue };
        cell.set_symbol(&cell_symbol(grid_cell));
        cell.set_style(cell_style(grid_cell, colors));
    }

    let cursor = content.cursor;
    let row = cursor.point.line.0 + display_offset;
    let column = cursor.point.column.0 as u16;
    let visible = cursor.shape != CursorShape::Hidden && row >= 0 && (row as u16) < area.height && column < area.width;
    visible.then(|| CursorPlacement {
        position: Position::new(area.x + column, area.y + row as u16),
        style: cursor_style(cursor.shape, term.cursor_style().blinking),
    })
}

fn cell_symbol(cell: &GridCell) -> String {
    if cell.flags.intersects(Flags::HIDDEN | Flags::LEADING_WIDE_CHAR_SPACER) {
        return " ".to_string();
    }
    let mut symbol = String::new();
    symbol.push(if cell.c == '\0' { ' ' } else { cell.c });
    if let Some(zero_width) = cell.zerowidth() {
        symbol.extend(zero_width);
    }
    symbol
}

fn cell_style(cell: &GridCell, colors: &Colors) -> Style {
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
    Style::default().fg(to_host_color(cell.fg, colors)).bg(to_host_color(cell.bg, colors)).add_modifier(modifiers)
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
    use super::*;

    #[test]
    fn named_ansi_colors_stay_palette_references() {
        let colors = Colors::default();
        assert_eq!(to_host_color(GridColor::Named(NamedColor::Red), &colors), Color::Indexed(1));
        assert_eq!(to_host_color(GridColor::Named(NamedColor::BrightWhite), &colors), Color::Indexed(15));
        assert_eq!(to_host_color(GridColor::Named(NamedColor::Foreground), &colors), Color::Reset);
        assert_eq!(to_host_color(GridColor::Named(NamedColor::Background), &colors), Color::Reset);
        assert_eq!(to_host_color(GridColor::Indexed(208), &colors), Color::Indexed(208));
    }

    #[test]
    fn colors_redefined_by_the_program_win() {
        let mut colors = Colors::default();
        colors[NamedColor::Background] = Some(alacritty_terminal::vte::ansi::Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(to_host_color(GridColor::Named(NamedColor::Background), &colors), Color::Rgb(1, 2, 3));
    }
}
