//! How an agent's status looks everywhere it appears: tab, header, overview.

use ratatui::style::Style;

use super::format::compact_duration;
use super::theme;
use crate::agent_status::AgentStatus;
use crate::app::{App, ProcessStatus};
use crate::workspace::ItemId;

pub struct AgentBadge {
    /// ▲ needs input · ◐ working · ✓ done · ○ idle/starting · ✕ ended or failed
    pub glyph: &'static str,
    /// "NEEDS INPUT", "WORKING"...
    pub label: String,
    /// Time in this status, e.g. "2m".
    pub elapsed: Option<String>,
    pub style: Style,
    pub needs_input: bool,
}

pub fn agent_badge(app: &App, agent: ItemId) -> AgentBadge {
    if let ProcessStatus::Exited { code, .. } = app.process_status(agent) {
        let label = match code {
            Some(0) => "EXITED".to_string(),
            Some(code) => format!("EXITED {code}"),
            None => "STOPPED".to_string(),
        };
        let style = if code == Some(0) {
            theme::muted()
        } else {
            theme::error()
        };
        return AgentBadge {
            glyph: "✕",
            label,
            elapsed: None,
            style,
            needs_input: false,
        };
    }
    let Some(activity) = app.activities.get(&agent) else {
        return AgentBadge {
            glyph: "○",
            label: "NOT RUNNING".into(),
            elapsed: None,
            style: theme::muted(),
            needs_input: false,
        };
    };
    let (glyph, label, style) = match activity.status {
        AgentStatus::Starting => ("○", "STARTING", theme::muted()),
        AgentStatus::Idle => ("○", "IDLE", theme::muted()),
        AgentStatus::Working => ("◐", "WORKING", theme::working()),
        AgentStatus::NeedsInput => ("▲", "NEEDS INPUT", theme::alert()),
        AgentStatus::Done => ("✓", "DONE", theme::muted()),
        AgentStatus::Failed => ("✕", "ERROR", theme::error()),
    };
    AgentBadge {
        glyph,
        label: label.to_string(),
        elapsed: Some(compact_duration(activity.since.elapsed())),
        style,
        needs_input: activity.needs_input(),
    }
}
