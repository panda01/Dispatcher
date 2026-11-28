//! Colors from the "Agent terminal TUI" design canvas. Backgrounds stay the
//! host terminal's own (Color::Reset) except for highlighted panels, so the
//! chrome matches the programs running inside.

use ratatui::style::{Color, Modifier, Style};

pub const TEXT: Color = Color::Rgb(0xc9, 0xce, 0xd6);
pub const MUTED: Color = Color::Rgb(0x8a, 0x93, 0xa0);
pub const BRIGHT: Color = Color::Rgb(0xff, 0xff, 0xff);
pub const BORDER: Color = Color::Rgb(0x2a, 0x2f, 0x38);
pub const PANEL: Color = Color::Rgb(0x1c, 0x21, 0x29);
pub const WORKING: Color = Color::Rgb(0x6a, 0xa9, 0xff);
pub const ERROR: Color = Color::Rgb(0xff, 0x8a, 0x7a);

pub fn text() -> Style {
    Style::new().fg(TEXT)
}

pub fn muted() -> Style {
    Style::new().fg(MUTED)
}

pub fn bright_bold() -> Style {
    Style::new().fg(BRIGHT).add_modifier(Modifier::BOLD)
}

pub fn panel() -> Style {
    Style::new().bg(PANEL)
}

pub fn error() -> Style {
    Style::new().fg(ERROR)
}

pub fn working() -> Style {
    Style::new().fg(WORKING)
}
