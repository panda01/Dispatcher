use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::vte::ansi::Rgb;

use crate::agent_status::HookEvent;
use crate::frame_writer::FrameWritten;

pub type SessionId = u64;

/// Formats a color into the reply a program expects for OSC 4/10/11 queries.
pub type ColorReplyFormatter = Arc<dyn Fn(Rgb) -> String + Sync + Send + 'static>;
/// Formats the pane's pixel size into the reply for a `CSI 14 t` query.
pub type SizeReplyFormatter = Arc<dyn Fn(WindowSize) -> String + Sync + Send + 'static>;

/// Everything the main loop reacts to. Produced by the input thread, the
/// per-session PTY threads, the hook server and the frame writer.
pub enum AppEvent {
    /// A key, paste, mouse or resize event, and when the input thread read it.
    Input(crossterm::event::Event, Instant),
    InputFailed(String),
    /// This session's screen changed; its output was parsed at that instant.
    Redraw(SessionId, Instant),
    /// The emulator wants to answer the program (cursor position, device attributes...).
    PtyWrite(SessionId, Vec<u8>),
    ColorRequest(SessionId, usize, ColorReplyFormatter),
    TextAreaSizeRequest(SessionId, SizeReplyFormatter),
    /// `None` when the process ended without an exit status (killed by a signal).
    ChildExited(SessionId, Option<i32>),
    /// A claude hook fired in the process of this session. The instant its
    /// connection was accepted gives the order claude sent the reports in.
    ClaudeHook(SessionId, HookEvent, Instant),
    /// The program set its window title (OSC 0/2).
    Title(SessionId, String),
    /// A frame reached the host terminal.
    FrameWritten(FrameWritten),
    /// Writing to the host terminal failed; nothing more can be shown.
    OutputFailed(String),
}
