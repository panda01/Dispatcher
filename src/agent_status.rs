//! What each claude agent is doing, derived from its hook events.

use std::path::Path;
use std::time::Instant;

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentStatus {
    /// Launched; claude hasn't reported in yet.
    Starting,
    /// At the prompt with nothing asked yet.
    Idle,
    Working,
    /// A permission prompt or a question dialog: claude is blocked until the user answers.
    NeedsInput,
    Done,
    /// The turn ended with an API error.
    Failed,
}

/// A claude hook event, reduced to what dispatcher needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HookEvent {
    SessionStart,
    UserPromptSubmit,
    /// PreToolUse: claude started a tool call.
    ToolStarted,
    /// PostToolUse or PostToolUseFailure: a tool call ended.
    ToolFinished {
        call: ToolCall,
    },
    PermissionRequest {
        question: String,
        call: ToolCall,
    },
    /// `notification_type` with its message.
    Notification {
        kind: String,
        message: String,
    },
    Stop {
        last_message: String,
    },
    StopFailure {
        error: String,
    },
    SessionEnd,
    Other(String),
}

/// One tool call as claude's hooks describe it. A PermissionRequest carries no
/// `tool_use_id`, so the tool's name and input tie it to the call's other reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCall {
    pub tool_name: String,
    pub tool_input: Value,
}

#[derive(Clone, Debug)]
pub struct AgentActivity {
    pub status: AgentStatus,
    pub since: Instant,
    /// What the agent is waiting on, e.g. "Allow this edit to src/routes.ts?".
    pub attention: Option<String>,
    /// The question claude ended its last reply with ("Should I add the entry now?").
    /// Shown as a follow-up tag. Claude isn't blocked, so it never counts as waiting.
    pub follow_up: Option<String>,
    /// When the report behind the current status was sent.
    status_sent_at: Option<Instant>,
    /// The tool call an open permission prompt is about.
    permission_call: Option<ToolCall>,
}

impl AgentActivity {
    pub fn starting() -> Self {
        Self {
            status: AgentStatus::Starting,
            since: Instant::now(),
            attention: None,
            follow_up: None,
            status_sent_at: None,
            permission_call: None,
        }
    }

    /// Applies a hook event that claude sent at `sent_at`. Reports can arrive out
    /// of order (a large one takes longer to read), so one sent before the
    /// report behind the current status is outdated and ignored.
    /// `since` only moves when the status actually changes,
    /// so "working · 6m" counts from the start of the work, not the latest tool call.
    pub fn apply(&mut self, event: &HookEvent, sent_at: Instant) {
        let Some((status, attention)) = transition(event) else {
            return;
        };
        if self.status_sent_at.is_some_and(|latest| sent_at < latest)
            || self.is_other_tool_finishing(event)
        {
            return;
        }
        self.status_sent_at = Some(sent_at);
        if status != self.status {
            self.since = Instant::now();
        }
        self.status = status;
        self.attention = attention;
        self.follow_up = match event {
            HookEvent::Stop { last_message } => final_question(last_message),
            _ => None,
        };
        self.permission_call = match event {
            HookEvent::PermissionRequest { call, .. } => Some(call.clone()),
            _ => None,
        };
    }

    /// A tool running in parallel can finish while claude still waits on a
    /// permission prompt for another call. Every hook is its own process, so the
    /// two reports can connect in either order and their stamps can't tell which
    /// came first. Only the prompted call's own end means the prompt was
    /// answered. A tool *starting* after the prompt does too: claude moved on,
    /// for example after the user declined with feedback.
    fn is_other_tool_finishing(&self, event: &HookEvent) -> bool {
        match (event, &self.permission_call) {
            (HookEvent::ToolFinished { call }, Some(prompted)) => call != prompted,
            _ => false,
        }
    }

    pub fn needs_input(&self) -> bool {
        self.status == AgentStatus::NeedsInput
    }

    /// Claude fires no hook when the user interrupts a turn with Esc, but its
    /// window title goes back to "✳ name" (it shows a spinner while working).
    /// `seen_at` is when the title was read from claude's output. It becomes the
    /// status's stamp, so a report sent before the interrupt but read after it
    /// can't put the agent back on working. A report sent afterwards still wins.
    pub fn apply_title(&mut self, title: &str, seen_at: Instant) {
        if self.status == AgentStatus::Working && title_shows_idle(title) {
            self.status = AgentStatus::Idle;
            self.since = Instant::now();
            self.attention = None;
            self.status_sent_at = Some(seen_at);
        }
    }
}

/// "✳ api-refactor" while claude waits at its prompt; "◐ api-refactor" (spinning) while it works.
fn title_shows_idle(title: &str) -> bool {
    title.trim_start().starts_with('✳')
}

/// The status a hook event moves an agent to, or `None` if it changes nothing.
fn transition(event: &HookEvent) -> Option<(AgentStatus, Option<String>)> {
    match event {
        HookEvent::SessionStart => Some((AgentStatus::Idle, None)),
        HookEvent::UserPromptSubmit | HookEvent::ToolStarted | HookEvent::ToolFinished { .. } => {
            Some((AgentStatus::Working, None))
        }
        HookEvent::PermissionRequest { question, .. } => {
            Some((AgentStatus::NeedsInput, Some(question.clone())))
        }
        HookEvent::Notification { kind, message } if kind == "elicitation_dialog" => {
            Some((AgentStatus::NeedsInput, Some(message.clone())))
        }
        // A question at the end of a reply is a follow-up (see `AgentActivity::follow_up`), not a block.
        HookEvent::Stop { .. } => Some((AgentStatus::Done, None)),
        HookEvent::StopFailure { error } => Some((AgentStatus::Failed, Some(error.clone()))),
        // permission_prompt repeats PermissionRequest ~6s later; idle_prompt is a 60s reminder.
        HookEvent::Notification { .. } | HookEvent::SessionEnd | HookEvent::Other(_) => None,
    }
}

/// The last line of claude's reply, if it's a question for the user.
fn final_question(message: &str) -> Option<String> {
    let last_line = message
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())?;
    let cleaned = last_line
        .trim_matches(|c: char| c == '*' || c == '_' || c == '`')
        .trim();
    cleaned.ends_with('?').then(|| cleaned.to_string())
}

/// Parses the JSON a hook receives on stdin.
pub fn parse_hook_payload(payload: &str) -> anyhow::Result<HookEvent> {
    let json: Value = serde_json::from_str(payload)?;
    let field = |name: &str| {
        json.get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let tool_call = || ToolCall {
        tool_name: field("tool_name"),
        tool_input: json.get("tool_input").cloned().unwrap_or_default(),
    };
    let event_name = field("hook_event_name");
    Ok(match event_name.as_str() {
        "SessionStart" => HookEvent::SessionStart,
        "UserPromptSubmit" => HookEvent::UserPromptSubmit,
        "PreToolUse" => HookEvent::ToolStarted,
        "PostToolUse" | "PostToolUseFailure" => HookEvent::ToolFinished { call: tool_call() },
        "PermissionRequest" => {
            let call = tool_call();
            let question = permission_question(&call, Path::new(&field("cwd")));
            HookEvent::PermissionRequest { question, call }
        }
        "Notification" => HookEvent::Notification {
            kind: field("notification_type"),
            message: field("message"),
        },
        "Stop" => HookEvent::Stop {
            last_message: field("last_assistant_message"),
        },
        "StopFailure" => {
            let error = ["error", "error_message", "message"]
                .iter()
                .map(|name| field(name))
                .find(|text| !text.is_empty());
            HookEvent::StopFailure {
                error: error.unwrap_or_else(|| "the turn failed with an API error".to_string()),
            }
        }
        "SessionEnd" => HookEvent::SessionEnd,
        _ => HookEvent::Other(event_name),
    })
}

/// "Allow this edit to src/routes.ts?" from a permission request's tool and input.
fn permission_question(call: &ToolCall, cwd: &Path) -> String {
    let input = |name: &str| {
        call.tool_input
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let relative = |path: &str| {
        let path = Path::new(path);
        path.strip_prefix(cwd).unwrap_or(path).display().to_string()
    };
    match call.tool_name.as_str() {
        "Edit" | "MultiEdit" => format!("Allow this edit to {}?", relative(input("file_path"))),
        "Write" => format!("Allow writing {}?", relative(input("file_path"))),
        "NotebookEdit" => format!("Allow this edit to {}?", relative(input("notebook_path"))),
        "Bash" => format!("Allow running `{}`?", shorten(input("command"), 60)),
        "WebFetch" => format!("Allow fetching {}?", input("url")),
        "" => "Allow this action?".to_string(),
        other => format!("Allow {other}?"),
    }
}

fn shorten(text: &str, max_chars: usize) -> String {
    let first_line = text.lines().next().unwrap_or_default();
    if first_line.chars().count() <= max_chars && !text.contains('\n') {
        return first_line.to_string();
    }
    let kept: String = first_line
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect();
    format!("{kept}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn activity_after(events: &[&str]) -> AgentActivity {
        let mut activity = AgentActivity::starting();
        for payload in events {
            activity.apply(&parse_hook_payload(payload).unwrap(), Instant::now());
        }
        activity
    }

    #[test]
    fn a_turn_goes_idle_working_done() {
        let activity =
            activity_after(&[r#"{"hook_event_name":"SessionStart","source":"startup"}"#]);
        assert_eq!(activity.status, AgentStatus::Idle);
        let activity = activity_after(&[
            r#"{"hook_event_name":"SessionStart"}"#,
            r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#,
            r#"{"hook_event_name":"PreToolUse","tool_name":"Read"}"#,
        ]);
        assert_eq!(activity.status, AgentStatus::Working);
        let activity = activity_after(&[
            r#"{"hook_event_name":"UserPromptSubmit"}"#,
            r#"{"hook_event_name":"Stop","last_assistant_message":"All done.\n\nChangelog written."}"#,
        ]);
        assert_eq!(activity.status, AgentStatus::Done);
        assert_eq!(activity.attention, None);
    }

    #[test]
    fn permission_requests_need_input_with_a_readable_question() {
        let activity = activity_after(&[
            r#"{"hook_event_name":"PermissionRequest","cwd":"/code/shop","tool_name":"Edit","tool_input":{"file_path":"/code/shop/src/routes.ts"}}"#,
        ]);
        assert_eq!(activity.status, AgentStatus::NeedsInput);
        assert_eq!(
            activity.attention.as_deref(),
            Some("Allow this edit to src/routes.ts?")
        );
        let bash = activity_after(&[
            r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"rm -rf build"}}"#,
        ]);
        assert_eq!(
            bash.attention.as_deref(),
            Some("Allow running `rm -rf build`?")
        );
    }

    #[test]
    fn a_reply_ending_in_a_question_is_done_with_a_follow_up() {
        let activity = activity_after(&[
            r#"{"hook_event_name":"Stop","last_assistant_message":"Both jest and vitest are configured.\n\n**Which test runner should I use?**\n"}"#,
        ]);
        assert_eq!(activity.status, AgentStatus::Done);
        assert!(
            !activity.needs_input(),
            "claude isn't blocked on a follow-up"
        );
        assert_eq!(activity.attention, None);
        assert_eq!(
            activity.follow_up.as_deref(),
            Some("Which test runner should I use?")
        );
    }

    #[test]
    fn a_follow_up_lasts_until_the_next_prompt() {
        let mut activity = activity_after(&[
            r#"{"hook_event_name":"Stop","last_assistant_message":"Should I add the entry now?"}"#,
            r#"{"hook_event_name":"Notification","notification_type":"idle_prompt","message":"Claude is waiting"}"#,
        ]);
        assert_eq!(
            activity.follow_up.as_deref(),
            Some("Should I add the entry now?")
        );
        activity.apply(&HookEvent::UserPromptSubmit, Instant::now());
        assert_eq!(activity.status, AgentStatus::Working);
        assert_eq!(activity.follow_up, None);
        activity.apply(
            &HookEvent::Stop {
                last_message: "Entry added.".into(),
            },
            Instant::now(),
        );
        assert_eq!(activity.status, AgentStatus::Done);
        assert_eq!(activity.follow_up, None);
    }

    #[test]
    fn tool_use_after_a_permission_prompt_means_working_again() {
        let activity = activity_after(&[
            r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"}}"#,
            r#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"ls"}}"#,
        ]);
        assert_eq!(activity.status, AgentStatus::Working);
        assert_eq!(activity.attention, None);
    }

    #[test]
    fn a_parallel_tool_finishing_leaves_a_permission_prompt_open() {
        let mut activity = activity_after(&[
            r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"rm x"}}"#,
            // Read ran in parallel; its report is stamped after the prompt's.
            r#"{"hook_event_name":"PostToolUse","tool_name":"Read","tool_input":{"file_path":"/tmp/foo"}}"#,
        ]);
        assert_eq!(activity.status, AgentStatus::NeedsInput);
        assert_eq!(activity.attention.as_deref(), Some("Allow running `rm x`?"));
        let approved = parse_hook_payload(
            r#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"rm x"}}"#,
        )
        .unwrap();
        activity.apply(&approved, Instant::now());
        assert_eq!(activity.status, AgentStatus::Working);
    }

    #[test]
    fn a_tool_starting_after_a_permission_prompt_means_claude_moved_on() {
        // The user declined with feedback, and claude tried something else.
        let activity = activity_after(&[
            r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"rm x"}}"#,
            r#"{"hook_event_name":"PreToolUse","tool_name":"Glob","tool_input":{"pattern":"*"}}"#,
        ]);
        assert_eq!(activity.status, AgentStatus::Working);
        assert_eq!(activity.attention, None);
    }

    #[test]
    fn a_report_sent_before_an_interrupt_is_outdated() {
        let started = Instant::now();
        let at = |ms| started + std::time::Duration::from_millis(ms);
        let mut activity = AgentActivity::starting();
        activity.apply(&HookEvent::UserPromptSubmit, at(0));
        activity.apply_title("✳ gamma", at(20));
        // Sent while claude still worked, read after the interrupt.
        activity.apply(&HookEvent::ToolStarted, at(10));
        assert_eq!(activity.status, AgentStatus::Idle);
        // A new prompt after the interrupt still counts.
        activity.apply(&HookEvent::UserPromptSubmit, at(30));
        assert_eq!(activity.status, AgentStatus::Working);
    }

    #[test]
    fn reminder_notifications_change_nothing() {
        let activity = activity_after(&[
            r#"{"hook_event_name":"Stop","last_assistant_message":"Done."}"#,
            r#"{"hook_event_name":"Notification","notification_type":"idle_prompt","message":"Claude is waiting"}"#,
        ]);
        assert_eq!(activity.status, AgentStatus::Done);
    }

    #[test]
    fn elicitation_dialogs_need_input() {
        let activity = activity_after(&[
            r#"{"hook_event_name":"Notification","notification_type":"elicitation_dialog","message":"Pick a database"}"#,
        ]);
        assert_eq!(activity.status, AgentStatus::NeedsInput);
        assert_eq!(activity.attention.as_deref(), Some("Pick a database"));
    }

    #[test]
    fn status_time_only_resets_when_the_status_changes() {
        let mut activity = AgentActivity::starting();
        activity.apply(&HookEvent::UserPromptSubmit, Instant::now());
        let started_working = activity.since;
        std::thread::sleep(std::time::Duration::from_millis(5));
        activity.apply(&HookEvent::ToolStarted, Instant::now());
        assert_eq!(activity.since, started_working);
    }

    #[test]
    fn a_report_sent_before_the_current_status_is_outdated() {
        let tool_finished_sent = Instant::now();
        let permission_sent = tool_finished_sent + std::time::Duration::from_millis(1);
        let mut activity = AgentActivity::starting();
        let permission = parse_hook_payload(
            r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"}}"#,
        )
        .unwrap();
        activity.apply(&permission, permission_sent);
        // Sent earlier, but a large report takes longer to read, so it arrives last.
        activity.apply(&HookEvent::ToolStarted, tool_finished_sent);
        assert_eq!(activity.status, AgentStatus::NeedsInput);
        assert_eq!(activity.attention.as_deref(), Some("Allow running `ls`?"));
    }

    #[test]
    fn an_idle_title_ends_an_interrupted_turn() {
        let mut activity = AgentActivity::starting();
        activity.apply(&HookEvent::UserPromptSubmit, Instant::now());
        activity.apply_title("◐ gamma", Instant::now());
        assert_eq!(activity.status, AgentStatus::Working);
        activity.apply_title("✳ gamma", Instant::now());
        assert_eq!(activity.status, AgentStatus::Idle);
    }

    #[test]
    fn an_idle_title_does_not_hide_a_follow_up_or_a_finished_turn() {
        let mut activity = AgentActivity::starting();
        activity.apply(
            &HookEvent::Stop {
                last_message: "Should I continue?".into(),
            },
            Instant::now(),
        );
        activity.apply_title("✳ gamma", Instant::now());
        assert_eq!(activity.status, AgentStatus::Done);
        assert_eq!(activity.follow_up.as_deref(), Some("Should I continue?"));
        activity.apply(
            &HookEvent::Stop {
                last_message: "Done.".into(),
            },
            Instant::now(),
        );
        activity.apply_title("✳ gamma", Instant::now());
        assert_eq!(activity.status, AgentStatus::Done);
    }

    #[test]
    fn long_commands_are_shortened() {
        assert_eq!(shorten("echo hi", 60), "echo hi");
        assert_eq!(shorten("line one\nline two", 60), "line one…");
        assert_eq!(shorten(&"x".repeat(80), 10), format!("{}…", "x".repeat(9)));
    }
}
