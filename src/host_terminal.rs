//! Puts the real terminal (iTerm2) into the state dispatcher needs, and always
//! puts it back, even after a panic.

use std::io::{self, Write, stdout};
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::cursor::{SetCursorStyle, Show};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

static KEYBOARD_FLAGS_PUSHED: AtomicBool = AtomicBool::new(false);
/// Set by [`restore`]: from then on, [`HostOutput`] refuses to draw.
static OUTPUT_CLOSED: AtomicBool = AtomicBool::new(false);

/// Where frames go: stdout, until the terminal is restored. Each write holds
/// stdout's lock while it checks [`OUTPUT_CLOSED`] and writes the whole buffer.
/// `restore` also writes through stdout's lock, so a frame either goes out whole
/// before the restore sequences or not at all. A crash on another thread can't
/// leave UI on the user's shell, and the refused write makes the app quit.
pub struct HostOutput;

impl HostOutput {
    fn ensure_open() -> io::Result<()> {
        if OUTPUT_CLOSED.load(Ordering::SeqCst) {
            return Err(io::Error::other("the terminal was restored after a crash"));
        }
        Ok(())
    }
}

impl Write for HostOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut out = stdout().lock();
        Self::ensure_open()?;
        out.write(bytes)
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut out = stdout().lock();
        Self::ensure_open()?;
        out.write_all(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        stdout().flush()
    }
}

pub fn enter_raw_mode() -> io::Result<()> {
    enable_raw_mode()
}

/// Alternate screen, mouse, bracketed paste and, when the host supports it, the
/// kitty keyboard protocol (so Ctrl+Shift+letter is distinguishable from Ctrl+letter).
pub fn enter_ui(host_supports_kitty_keyboard: bool) -> io::Result<()> {
    let mut out = stdout();
    execute!(
        out,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    if host_supports_kitty_keyboard {
        execute!(
            out,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
        KEYBOARD_FLAGS_PUSHED.store(true, Ordering::SeqCst);
    }
    Ok(())
}

/// Best effort: every step runs even if an earlier one fails.
pub fn restore() {
    OUTPUT_CLOSED.store(true, Ordering::SeqCst);
    let mut out = stdout();
    if KEYBOARD_FLAGS_PUSHED.swap(false, Ordering::SeqCst) {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(
        out,
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen,
        SetCursorStyle::DefaultUserShape,
        Show
    );
    let _ = disable_raw_mode();
}

pub fn install_panic_hook() {
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        previous_hook(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_drawn_once_the_terminal_is_restored() {
        OUTPUT_CLOSED.store(true, Ordering::SeqCst);
        let refused = HostOutput.write_all(b"frame").unwrap_err();
        assert_eq!(
            refused.to_string(),
            "the terminal was restored after a crash"
        );
    }
}
