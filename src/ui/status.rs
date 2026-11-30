//! How an agent's status looks everywhere it appears: tab, header, overview.

use ratatui::style::Style;

use super::format::compact_duration;
use super::theme;
use crate::agent_status::AgentStatus;
use crate::app::{App, ProcessStatus, WorktreeSetup};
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
    /// The question a finished reply ended with: shown as a "? follow-up" tag.
    pub follow_up: Option<String>,
}

/// Shown next to "✓ DONE" when claude's reply ended with a question.
pub const FOLLOW_UP_TAG: &str = "? follow-up";

impl AgentBadge {
    /// The one glyph shown where there's room for only one (tabs, overview rows):
    /// a follow-up's "?" wins over "✓".
    pub fn marker(&self) -> (&'static str, Style) {
        match self.follow_up {
            Some(_) => ("?", theme::follow_up()),
            None => (self.glyph, self.style),
        }
    }
}

pub fn agent_badge(app: &App, agent: ItemId) -> AgentBadge {
    if let Some(setup) = app.worktree_setup(agent) {
        let (glyph, label, style) = match setup {
            WorktreeSetup::Creating { .. } => ("○", "SETTING UP", theme::muted()),
            WorktreeSetup::Failed(_) => ("✕", "WORKTREE FAILED", theme::error()),
        };
        return AgentBadge {
            glyph,
            label: label.to_string(),
            elapsed: None,
            style,
            needs_input: false,
            follow_up: None,
        };
    }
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
            follow_up: None,
        };
    }
    let Some(activity) = app.activities.get(&agent) else {
        return AgentBadge {
            glyph: "○",
            label: "NOT RUNNING".into(),
            elapsed: None,
            style: theme::muted(),
            needs_input: false,
            follow_up: None,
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
        follow_up: activity.follow_up.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done_badge(follow_up: Option<&str>) -> AgentBadge {
        AgentBadge {
            glyph: "✓",
            label: "DONE".into(),
            elapsed: None,
            style: theme::muted(),
            needs_input: false,
            follow_up: follow_up.map(str::to_string),
        }
    }

    #[test]
    fn a_follow_up_shows_a_question_mark_where_only_one_glyph_fits() {
        assert_eq!(
            done_badge(Some("Should I continue?")).marker(),
            ("?", theme::follow_up())
        );
        assert_eq!(done_badge(None).marker(), ("✓", theme::muted()));
    }
}
