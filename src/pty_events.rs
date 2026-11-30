use std::sync::mpsc::Sender;
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener};

use crate::app_event::{AppEvent, SessionId};

/// Receives alacritty's terminal events on the PTY thread and forwards the ones
/// the app must act on to the main loop.
#[derive(Clone)]
pub struct PtyEventProxy {
    session_id: SessionId,
    app_events: Sender<AppEvent>,
}

impl PtyEventProxy {
    pub fn new(session_id: SessionId, app_events: Sender<AppEvent>) -> Self {
        Self {
            session_id,
            app_events,
        }
    }
}

impl EventListener for PtyEventProxy {
    fn send_event(&self, event: Event) {
        let id = self.session_id;
        let app_event = match event {
            Event::Wakeup => AppEvent::Redraw(id, Instant::now()),
            Event::PtyWrite(text) => AppEvent::PtyWrite(id, text.into_bytes()),
            Event::ColorRequest(index, formatter) => AppEvent::ColorRequest(id, index, formatter),
            Event::TextAreaSizeRequest(formatter) => AppEvent::TextAreaSizeRequest(id, formatter),
            Event::ChildExit(status) => AppEvent::ChildExited(id, status.code()),
            Event::Exit => AppEvent::ChildExited(id, None),
            Event::Title(title) => AppEvent::Title(id, title, Instant::now()),
            // macOS has one clipboard, so a copy to the "primary selection" lands there too.
            Event::ClipboardStore(_, text) => AppEvent::CopyToClipboard(id, text),
            // Programs may write the clipboard but never read it: what you copied
            // elsewhere (a password, say) stays out of their reach.
            Event::ClipboardLoad(..) => return,
            // Bells are not wired up yet; mouse-cursor and blink changes don't
            // matter inside a TUI.
            Event::ResetTitle
            | Event::Bell
            | Event::MouseCursorDirty
            | Event::CursorBlinkingChange => return,
        };
        // A send error means the main loop has ended; the app is shutting down.
        let _ = self.app_events.send(app_event);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};

    use alacritty_terminal::term::ClipboardType;

    use super::*;

    #[test]
    fn programs_can_write_the_clipboard_but_not_read_it() {
        let (app_events, events) = mpsc::channel();
        let proxy = PtyEventProxy::new(7, app_events);
        proxy.send_event(Event::ClipboardStore(
            ClipboardType::Clipboard,
            "copied".into(),
        ));
        proxy.send_event(Event::ClipboardLoad(
            ClipboardType::Clipboard,
            Arc::new(|text| text.to_string()),
        ));
        drop(proxy);
        let forwarded: Vec<AppEvent> = events.iter().collect();
        assert_eq!(forwarded.len(), 1);
        assert!(matches!(
            &forwarded[0],
            AppEvent::CopyToClipboard(7, text) if text == "copied"
        ));
    }
}
