use std::sync::Arc;

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::vte::ansi::Rgb;

use crate::agent_status::HookEvent;

pub type SessionId = u64;

/// Formats a color into the reply a program expects for OSC 4/10/11 queries.
pub type ColorReplyFormatter = Arc<dyn Fn(Rgb) -> String + Sync + Send + 'static>;
/// Formats the pane's pixel size into the reply for a `CSI 14 t` query.
pub type SizeReplyFormatter = Arc<dyn Fn(WindowSize) -> String + Sync + Send + 'static>;

/// Everything the main loop reacts to. Produced by the input thread and by the
/// per-session PTY threads.
pub enum AppEvent {
    Input(crossterm::event::Event),
    InputFailed(String),
    /// Some session's screen changed.
    Redraw,
    /// The emulator wants to answer the program (cursor position, device attributes...).
    PtyWrite(SessionId, Vec<u8>),
    ColorRequest(SessionId, usize, ColorReplyFormatter),
    TextAreaSizeRequest(SessionId, SizeReplyFormatter),
    /// `None` when the process ended without an exit status (killed by a signal).
    ChildExited(SessionId, Option<i32>),
    /// A claude hook fired in the process of this session.
    ClaudeHook(SessionId, HookEvent),
    /// The program set its window title (OSC 0/2).
    Title(SessionId, String),
}
