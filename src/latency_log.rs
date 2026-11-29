//! Notices when what you type is slow to show, and says where the time went.
//!
//! Each key press or paste is followed from the moment the input thread read
//! it, through the main loop handling it and the program answering it, to the
//! frame that showed the answer reaching the host terminal. Nothing is written
//! while things are fast. A second with something slow in it ends in one
//! report line, so a long slow spell can't flood the log.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::app_event::SessionId;
use crate::frame_writer::FrameWritten;

/// Keypress to screen.
pub const SLOW_KEY: Duration = Duration::from_millis(50);
/// Rendering plus writing one frame.
pub const SLOW_FRAME: Duration = Duration::from_millis(16);
/// Waiting for a program's screen while its output is being read.
pub const SLOW_SCREEN_LOCK: Duration = Duration::from_millis(5);
/// From a hook connecting to its report being read.
pub const SLOW_HOOK: Duration = Duration::from_millis(100);
/// A key sent to a program that hasn't printed anything since.
const NO_ANSWER_AFTER: Duration = Duration::from_secs(2);
const REPORT_EVERY: Duration = Duration::from_secs(1);

/// Written once at startup, so the log shows the build has this logging.
pub fn thresholds_line() -> String {
    format!(
        "slow-input logging: keys over {}, frames over {}, screen locks over {}, hooks over {}, no output after {}",
        ms(SLOW_KEY),
        ms(SLOW_FRAME),
        ms(SLOW_SCREEN_LOCK),
        ms(SLOW_HOOK),
        ms(NO_ANSWER_AFTER)
    )
}

/// Where a key press or paste went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    /// Into dispatcher itself: a prompt, a shortcut, the overview.
    Ui,
    /// Into the program of this session.
    Program(SessionId),
}

#[derive(Default)]
pub struct LatencyLog {
    keys: Vec<PendingKey>,
    /// The frame being written right now, and how long it took to render.
    frame_in_flight: Option<(u64, Duration)>,
    second: Second,
}

struct PendingKey {
    read_at: Instant,
    queued: Duration,
    handling: Duration,
    typed: Typed,
    /// When the bytes were handed to the program (or the UI had handled the key).
    sent_at: Instant,
    answered_at: Option<Instant>,
    /// The frame that shows it, once one has been rendered after it was ready.
    shown_in: Option<u64>,
}

impl PendingKey {
    fn is_ready_to_show(&self) -> bool {
        match self.typed {
            Typed::Ui => true,
            Typed::Program(_) => self.answered_at.is_some(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct KeyTiming {
    total: Duration,
    queued: Duration,
    handling: Duration,
    /// The session and how long it took to answer, for keys sent to a program.
    answer: Option<(SessionId, Duration)>,
    drawing: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FrameTiming {
    total: Duration,
    rendering: Duration,
    writing: Duration,
    bytes: usize,
}

/// What happened in the second being counted.
#[derive(Default)]
struct Second {
    started: Option<Instant>,
    keys: u32,
    slow_keys: u32,
    worst_key: Option<KeyTiming>,
    unanswered: Vec<SessionId>,
    frames: u32,
    slow_frames: u32,
    worst_frame: Option<FrameTiming>,
    bytes_out: usize,
    writing: Duration,
    inputs: u32,
    hooks: u32,
    output_by_session: BTreeMap<SessionId, u32>,
}

impl LatencyLog {
    /// An input event was handled at `handled_at` (read at `read_at`), taking
    /// `handling`. `typed` is `None` for events that aren't typing (mouse, resize).
    pub fn input(
        &mut self,
        read_at: Instant,
        handled_at: Instant,
        handling: Duration,
        typed: Option<Typed>,
    ) {
        self.second.started.get_or_insert(handled_at);
        self.second.inputs += 1;
        let Some(typed) = typed else { return };
        self.keys.push(PendingKey {
            read_at,
            queued: handled_at.saturating_duration_since(read_at),
            handling,
            typed,
            sent_at: handled_at + handling,
            answered_at: None,
            shown_in: None,
        });
    }

    /// The program of `session` printed something, parsed at `output_at`.
    pub fn program_output(&mut self, session: SessionId, output_at: Instant) {
        self.second.started.get_or_insert(output_at);
        *self.second.output_by_session.entry(session).or_default() += 1;
        for key in &mut self.keys {
            if key.typed == Typed::Program(session)
                && key.answered_at.is_none()
                && output_at >= key.sent_at
            {
                key.answered_at = Some(output_at);
            }
        }
    }

    pub fn hook(&mut self) {
        self.second.hooks += 1;
    }

    /// Frame `frame` was rendered and handed to the writer. It shows every key
    /// that was ready before it.
    pub fn frame_rendered(&mut self, frame: u64, rendering: Duration) {
        self.frame_in_flight = Some((frame, rendering));
        for key in &mut self.keys {
            if key.shown_in.is_none() && key.is_ready_to_show() {
                key.shown_in = Some(frame);
            }
        }
    }

    pub fn frame_written(&mut self, written: FrameWritten) {
        let now = written.written_at;
        self.second.started.get_or_insert(now);
        self.second.frames += 1;
        self.second.bytes_out += written.bytes;
        self.second.writing += written.write_time;
        if let Some((frame, rendering)) = self.frame_in_flight.take()
            && frame == written.frame
        {
            self.second.count_frame(FrameTiming {
                total: rendering + written.write_time,
                rendering,
                writing: written.write_time,
                bytes: written.bytes,
            });
        }

        let mut still_pending = Vec::new();
        for key in std::mem::take(&mut self.keys) {
            if key.shown_in == Some(written.frame) {
                self.second.count_key(key_timing(&key, now));
            } else if let (Typed::Program(session), None) = (key.typed, key.answered_at)
                && now.saturating_duration_since(key.sent_at) >= NO_ANSWER_AFTER
            {
                self.second.keys += 1;
                self.second.unanswered.push(session);
            } else {
                still_pending.push(key);
            }
        }
        self.keys = still_pending;
    }

    /// Once a second has gone by since counting started: the report for it, if
    /// anything in it was slow. Counting then starts over.
    pub fn report_finished_second(&mut self, now: Instant) -> Option<String> {
        let started = self.second.started?;
        if now.saturating_duration_since(started) < REPORT_EVERY {
            return None;
        }
        std::mem::take(&mut self.second).report()
    }
}

fn key_timing(key: &PendingKey, shown_at: Instant) -> KeyTiming {
    let answer = match (key.typed, key.answered_at) {
        (Typed::Program(session), Some(answered_at)) => {
            Some((session, answered_at.saturating_duration_since(key.sent_at)))
        }
        _ => None,
    };
    let drawing_from = key.answered_at.unwrap_or(key.sent_at);
    KeyTiming {
        total: shown_at.saturating_duration_since(key.read_at),
        queued: key.queued,
        handling: key.handling,
        answer,
        drawing: shown_at.saturating_duration_since(drawing_from),
    }
}

impl Second {
    fn count_key(&mut self, timing: KeyTiming) {
        self.keys += 1;
        if timing.total <= SLOW_KEY {
            return;
        }
        self.slow_keys += 1;
        if self
            .worst_key
            .is_none_or(|worst| timing.total > worst.total)
        {
            self.worst_key = Some(timing);
        }
    }

    fn count_frame(&mut self, timing: FrameTiming) {
        if timing.total <= SLOW_FRAME {
            return;
        }
        self.slow_frames += 1;
        if self
            .worst_frame
            .is_none_or(|worst| timing.total > worst.total)
        {
            self.worst_frame = Some(timing);
        }
    }

    fn report(self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(key) = self.worst_key {
            let answer = key.answer.map_or(String::new(), |(session, waited)| {
                format!(", {} waiting for session {session}", ms(waited))
            });
            parts.push(format!(
                "{} of {} keys over {} (worst {}: {} queued, {} handling{answer}, {} drawing)",
                self.slow_keys,
                self.keys,
                ms(SLOW_KEY),
                ms(key.total),
                ms(key.queued),
                ms(key.handling),
                ms(key.drawing)
            ));
        }
        if !self.unanswered.is_empty() {
            let sessions: Vec<String> = self.unanswered.iter().map(u64::to_string).collect();
            let keys = match self.unanswered.len() {
                1 => "1 key".to_string(),
                count => format!("{count} keys"),
            };
            parts.push(format!(
                "{keys} got no output within {} (session {})",
                ms(NO_ANSWER_AFTER),
                sessions.join(", ")
            ));
        }
        if let Some(frame) = self.worst_frame {
            parts.push(format!(
                "{} of {} frames over {} (worst {}: {} rendering, {} writing {})",
                self.slow_frames,
                self.frames,
                ms(SLOW_FRAME),
                ms(frame.total),
                ms(frame.rendering),
                ms(frame.writing),
                kilobytes(frame.bytes)
            ));
        }
        if parts.is_empty() {
            return None;
        }
        let output: Vec<String> = self
            .output_by_session
            .iter()
            .map(|(session, count)| format!("session {session} ×{count}"))
            .collect();
        let output = if output.is_empty() {
            "none".to_string()
        } else {
            output.join(", ")
        };
        Some(format!(
            "slow second: {} · load: {} frames, {} out, {} writing, {} inputs, {} hooks, output from {output}",
            parts.join("; "),
            self.frames,
            kilobytes(self.bytes_out),
            ms(self.writing),
            self.inputs,
            self.hooks
        ))
    }
}

/// "0.4 ms", "12 ms", "2000 ms".
fn ms(duration: Duration) -> String {
    let millis = duration.as_secs_f64() * 1000.0;
    if millis < 10.0 {
        format!("{millis:.1} ms")
    } else {
        format!("{millis:.0} ms")
    }
}

/// "850 B", "12 KB".
fn kilobytes(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{} KB", bytes / 1024)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    fn millis(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn written(frame: u64, written_at: Instant, write_millis: u64, bytes: usize) -> FrameWritten {
        FrameWritten {
            frame,
            written_at,
            write_time: millis(write_millis),
            bytes,
        }
    }

    #[test]
    fn a_key_sent_to_a_program_is_shown_by_the_first_frame_after_its_answer() {
        let t0 = Instant::now();
        let mut log = LatencyLog::default();
        // Read at 0, picked up at 2, handled in 1: sent to the program at 3.
        log.input(t0, at(t0, 2), millis(1), Some(Typed::Program(7)));
        // A frame rendered before the answer can't show it.
        log.frame_rendered(1, millis(1));
        log.frame_written(written(1, at(t0, 5), 1, 100));
        log.program_output(7, at(t0, 83));
        log.frame_rendered(2, millis(2));
        log.frame_written(written(2, at(t0, 93), 8, 2048));
        let report = log
            .report_finished_second(at(t0, 1100))
            .expect("a slow key");
        assert!(
            report.contains(
                "1 of 1 keys over 50 ms (worst 93 ms: 2.0 ms queued, 1.0 ms handling, 80 ms waiting for session 7, 10 ms drawing)"
            ),
            "{report}"
        );
    }

    #[test]
    fn a_key_typed_into_dispatcher_is_shown_by_the_next_frame() {
        let t0 = Instant::now();
        let mut log = LatencyLog::default();
        log.input(t0, at(t0, 1), Duration::ZERO, Some(Typed::Ui));
        log.frame_rendered(1, millis(1));
        log.frame_written(written(1, at(t0, 70), 60, 4096));
        let report = log
            .report_finished_second(at(t0, 1100))
            .expect("a slow key");
        assert!(
            report.contains("(worst 70 ms: 1.0 ms queued, 0.0 ms handling, 69 ms drawing)"),
            "{report}"
        );
        assert!(!report.contains("waiting for session"), "{report}");
    }

    #[test]
    fn fast_keys_and_frames_are_not_reported() {
        let t0 = Instant::now();
        let mut log = LatencyLog::default();
        log.input(t0, at(t0, 1), millis(1), Some(Typed::Program(1)));
        log.program_output(1, at(t0, 9));
        log.frame_rendered(1, millis(1));
        log.frame_written(written(1, at(t0, 12), 2, 300));
        assert_eq!(log.report_finished_second(at(t0, 1100)), None);
    }

    #[test]
    fn output_from_another_session_does_not_answer_the_key() {
        let t0 = Instant::now();
        let mut log = LatencyLog::default();
        log.input(t0, t0, Duration::ZERO, Some(Typed::Program(1)));
        log.program_output(2, at(t0, 5));
        log.frame_rendered(1, millis(1));
        log.frame_written(written(1, at(t0, 8), 1, 100));
        log.program_output(1, at(t0, 300));
        log.frame_rendered(2, millis(1));
        log.frame_written(written(2, at(t0, 310), 1, 100));
        let report = log
            .report_finished_second(at(t0, 1100))
            .expect("a slow key");
        assert!(
            report.contains("300 ms waiting for session 1, 10 ms drawing"),
            "{report}"
        );
        assert!(
            report.contains("output from session 1 ×1, session 2 ×1"),
            "{report}"
        );
    }

    #[test]
    fn a_key_the_program_never_answers_is_reported_after_two_seconds() {
        let t0 = Instant::now();
        let mut log = LatencyLog::default();
        log.input(t0, t0, Duration::ZERO, Some(Typed::Program(4)));
        log.frame_rendered(1, millis(1));
        log.frame_written(written(1, at(t0, 1000), 1, 100));
        log.frame_rendered(2, millis(1));
        log.frame_written(written(2, at(t0, 2100), 1, 100));
        let report = log
            .report_finished_second(at(t0, 2200))
            .expect("an unanswered key");
        assert!(
            report.contains("1 key got no output within 2000 ms (session 4)"),
            "{report}"
        );
    }

    #[test]
    fn a_slow_frame_is_split_into_rendering_and_writing() {
        let t0 = Instant::now();
        let mut log = LatencyLog::default();
        log.frame_rendered(1, millis(3));
        log.frame_written(written(1, at(t0, 43), 40, 12 * 1024));
        let report = log
            .report_finished_second(at(t0, 1100))
            .expect("a slow frame");
        assert!(
            report.contains(
                "1 of 1 frames over 16 ms (worst 43 ms: 3.0 ms rendering, 40 ms writing 12 KB)"
            ),
            "{report}"
        );
        assert!(
            report.contains("load: 1 frames, 12 KB out, 40 ms writing"),
            "{report}"
        );
    }

    #[test]
    fn each_report_covers_one_finished_second_then_counting_starts_over() {
        let t0 = Instant::now();
        let mut log = LatencyLog::default();
        log.frame_rendered(1, millis(1));
        log.frame_written(written(1, t0, 30, 100));
        assert_eq!(log.report_finished_second(at(t0, 500)), None);
        assert!(log.report_finished_second(at(t0, 1000)).is_some());
        assert_eq!(log.report_finished_second(at(t0, 3000)), None);
    }
}
