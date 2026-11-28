//! Colors from the "Agent terminal TUI" design canvas. Backgrounds stay the
//! host terminal's own (Color::Reset) except for highlighted panels, so the
//! chrome matches the programs running inside.

use ratatui::style::{Color, Modifier, Style};

pub const TEXT: Color = Color::Rgb(0xc9, 0xce, 0xd6);
pub const MUTED: Color = Color::Rgb(0x8a, 0x93, 0xa0);
pub const BRIGHT: Color = Color::Rgb(0xff, 0xff, 0xff);
pub const BORDER: Color = Color::Rgb(0x2a, 0x2f, 0x38);
pub const PANEL: Color = Color::Rgb(0x1c, 0x21, 0x29);
/// The overview's selected agent or terminal. Lighter than PANEL so it stands
/// out on any dark background (PANEL alone nearly vanishes on #15191e).
pub const SELECTED: Color = Color::Rgb(0x34, 0x40, 0x4f);
pub const WORKING: Color = Color::Rgb(0x6a, 0xa9, 0xff);
pub const ERROR: Color = Color::Rgb(0xff, 0x8a, 0x7a);
/// "Needs input": the design's alert color, with dark text when used as a background.
pub const ALERT: Color = Color::Rgb(0xf2, 0xb8, 0x4b);
pub const ON_ALERT: Color = Color::Rgb(0x0e, 0x10, 0x13);
/// A finished agent whose reply ended with a question. Lavender, so it reads as
/// neither working (blue) nor blocked (amber). Not in the design canvas.
pub const FOLLOW_UP: Color = Color::Rgb(0xc3, 0x9b, 0xff);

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

pub fn selected() -> Style {
    Style::new().bg(SELECTED)
}

pub fn error() -> Style {
    Style::new().fg(ERROR)
}

pub fn working() -> Style {
    Style::new().fg(WORKING)
}

pub fn alert() -> Style {
    Style::new().fg(ALERT).add_modifier(Modifier::BOLD)
}

/// Dark bold text on the alert color: the waiting badge, banner and needs-input headers.
pub fn on_alert() -> Style {
    Style::new()
        .fg(ON_ALERT)
        .bg(ALERT)
        .add_modifier(Modifier::BOLD)
}

/// The "? follow-up" tag and the question it refers to.
pub fn follow_up() -> Style {
    Style::new().fg(FOLLOW_UP).add_modifier(Modifier::BOLD)
}
