//! Sends finished frames to the host terminal from their own thread.
//!
//! Writing to the host blocks when the host reads slowly (iTerm2 falling
//! behind). On the main loop that blocked every key until the write finished;
//! here only this thread waits, and the main loop keeps handling keys and
//! program output. It draws the next frame once this one is out, so frames
//! merge instead of queueing.

use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};

use crate::app_event::AppEvent;

/// Frames are numbered from this, in the order they are sent.
pub const FIRST_FRAME: u64 = 1;

/// Reported back once a frame has reached the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameWritten {
    pub frame: u64,
    pub written_at: Instant,
    /// How long the host took to take the bytes.
    pub write_time: Duration,
    pub bytes: usize,
}

/// What ratatui writes into. It only collects bytes; [`FrameSender::send_frame`]
/// hands them to the writer thread as one frame.
pub struct FrameWriter {
    pending: Rc<RefCell<Vec<u8>>>,
}

impl Write for FrameWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.pending.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    /// Nothing to do: frames leave whole, through `send_frame`.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The main loop's end: sends what the [`FrameWriter`] collected.
pub struct FrameSender {
    pending: Rc<RefCell<Vec<u8>>>,
    frames: Sender<(u64, Vec<u8>)>,
    next_frame: u64,
    thread: JoinHandle<()>,
}

/// Starts the writer thread, which writes to `out` and reports each frame to `app_events`.
pub fn start<W: Write + Send + 'static>(
    out: W,
    app_events: Sender<AppEvent>,
) -> Result<(FrameWriter, FrameSender)> {
    let (frames, to_write) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("frame writer".into())
        .spawn(move || write_frames(out, to_write, app_events))
        .context("starting the frame writer thread")?;
    let pending = Rc::new(RefCell::new(Vec::new()));
    let writer = FrameWriter {
        pending: Rc::clone(&pending),
    };
    let sender = FrameSender {
        pending,
        frames,
        next_frame: FIRST_FRAME,
        thread,
    };
    Ok((writer, sender))
}

impl FrameSender {
    /// Hands everything written since the last frame to the writer thread and
    /// returns the frame's number.
    pub fn send_frame(&mut self) -> Result<u64> {
        let frame = self.next_frame;
        self.next_frame += 1;
        let bytes = self.pending.take();
        self.frames
            .send((frame, bytes))
            .map_err(|_| anyhow!("the frame writer thread has stopped"))?;
        Ok(frame)
    }

    /// Waits until every frame already sent has been written.
    pub fn finish(self) {
        drop(self.frames);
        let _ = self.thread.join();
    }
}

fn write_frames<W: Write>(
    mut out: W,
    to_write: Receiver<(u64, Vec<u8>)>,
    app_events: Sender<AppEvent>,
) {
    for (frame, bytes) in to_write {
        let started = Instant::now();
        let event = match out.write_all(&bytes).and_then(|()| out.flush()) {
            Ok(()) => AppEvent::FrameWritten(FrameWritten {
                frame,
                written_at: Instant::now(),
                write_time: started.elapsed(),
                bytes: bytes.len(),
            }),
            Err(error) => AppEvent::OutputFailed(error.to_string()),
        };
        let failed = matches!(event, AppEvent::OutputFailed(_));
        // A send error means the main loop has ended; the app is shutting down.
        if app_events.send(event).is_err() || failed {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// Stands in for the host terminal.
    #[derive(Clone, Default)]
    struct HostTerminal(Arc<Mutex<Vec<u8>>>);

    impl Write for HostTerminal {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct BrokenHostTerminal;

    impl Write for BrokenHostTerminal {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("the terminal went away"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn next_event(events: &Receiver<AppEvent>) -> AppEvent {
        events
            .recv_timeout(Duration::from_secs(5))
            .expect("the frame writer reports every frame")
    }

    #[test]
    fn frames_reach_the_terminal_whole_and_in_order() {
        let host = HostTerminal::default();
        let (app_events, events) = mpsc::channel();
        let (mut writer, mut sender) = start(host.clone(), app_events).unwrap();
        writer.write_all(b"first ").unwrap();
        writer.flush().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert!(
            host.0.lock().unwrap().is_empty(),
            "nothing leaves before the frame is sent"
        );
        assert_eq!(sender.send_frame().unwrap(), FIRST_FRAME);
        writer.write_all(b"second").unwrap();
        assert_eq!(sender.send_frame().unwrap(), FIRST_FRAME + 1);

        for expected_frame in [FIRST_FRAME, FIRST_FRAME + 1] {
            match next_event(&events) {
                AppEvent::FrameWritten(written) => {
                    assert_eq!(written.frame, expected_frame);
                    assert_eq!(written.bytes, 6);
                }
                _ => panic!("expected FrameWritten"),
            }
        }
        sender.finish();
        assert_eq!(host.0.lock().unwrap().as_slice(), b"first second");
    }

    #[test]
    fn a_failed_write_is_reported() {
        let (app_events, events) = mpsc::channel();
        let (mut writer, mut sender) = start(BrokenHostTerminal, app_events).unwrap();
        writer.write_all(b"frame").unwrap();
        sender.send_frame().unwrap();
        match next_event(&events) {
            AppEvent::OutputFailed(message) => assert_eq!(message, "the terminal went away"),
            _ => panic!("expected OutputFailed"),
        }
        sender.finish();
    }
}
