//! The state of one live session's turn, kept explicitly (plan §4).
//!
//! A turn starts when Dovetail sends a prompt or Claude Code starts one by itself (`system/init`
//! comes first; an inbound message wakes an idle session, spike S2). It is over at a `result`,
//! but the session is only done when no background tasks remain: never on the first `result`
//! alone (stream rule 2). Claude Code's `session_state_changed` (`idle`) says when nothing is
//! queued; the input counts stand in for it only on streams that do not send it (task #62).

use dovetail_api::agents::{
    agent::{AgentStatus, PermissionMode},
    conversation::EntryId,
};
use dovetail_driver::PermissionMode as CliMode;

/// Maps the UI's mode to the CLI's.
pub fn to_cli(mode: PermissionMode) -> CliMode {
    match mode {
        PermissionMode::Auto => CliMode::Auto,
        PermissionMode::AcceptEdits => CliMode::AcceptEdits,
        PermissionMode::Manual => CliMode::Manual,
    }
}

/// Maps the CLI's mode name (`auto`, `acceptEdits`, `default`, `plan`, `dontAsk`) to the UI's.
/// Plan mode asks before acting, and `dontAsk` (side chats) runs nothing unapproved, so both
/// show as manual.
pub fn from_cli(name: &str) -> Option<PermissionMode> {
    Some(match CliMode::from_cli(name)? {
        CliMode::Auto => PermissionMode::Auto,
        CliMode::AcceptEdits => PermissionMode::AcceptEdits,
        CliMode::Manual | CliMode::Plan | CliMode::DontAsk => PermissionMode::Manual,
    })
}

/// The `<leader>sm` cycle: auto, acceptEdits, manual, auto (Decision 15).
pub fn next_mode(mode: PermissionMode) -> PermissionMode {
    match mode {
        PermissionMode::Auto => PermissionMode::AcceptEdits,
        PermissionMode::AcceptEdits => PermissionMode::Manual,
        PermissionMode::Manual => PermissionMode::Auto,
    }
}

/// The assistant entry currently receiving text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Streaming {
    /// The API message id the text belongs to.
    pub message_id: Option<String>,
    /// The conversation entry it streams into.
    pub entry: EntryId,
    /// Text confirmed by complete `assistant` lines so far; wins over the deltas.
    pub confirmed: String,
}

/// One turn's tool uses, folded into one summary line (readability rule).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolTally {
    /// The summary entry, once the turn has used a tool.
    pub entry: Option<EntryId>,
    /// Tool names in first-use order, with counts.
    pub counts: Vec<(String, u32)>,
}

impl ToolTally {
    /// Counts one use of `name`.
    pub fn add(&mut self, name: &str) {
        match self.counts.iter_mut().find(|(n, _)| n == name) {
            Some((_, count)) => *count += 1,
            None => self.counts.push((name.to_owned(), 1)),
        }
    }

    /// `Bash ×2 · Read · core_ask_user`.
    pub fn line(&self) -> String {
        self.counts
            .iter()
            .map(|(name, count)| {
                let name = name.strip_prefix("mcp__dovetail__").unwrap_or(name);
                if *count > 1 {
                    format!("{name} ×{count}")
                } else {
                    name.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// How long an interrupt may go unanswered before the turn is taken as over (task #62). Claude
/// Code answers an interrupt with the turn's `result` within a second (probe of 2026-12-21); a
/// session still silent after this is not going to end the turn on its own.
pub const INTERRUPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Where a live session's turn stands.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Turn {
    /// A turn is running, or an input sent to the session waits to be taken up.
    pub running: bool,
    /// Ids of the background tasks still running (from `background_tasks_changed`, less the
    /// ones a terminal `task_notification` has reported since).
    pub background: Vec<String>,
    /// The assistant entry receiving text.
    pub streaming: Option<Streaming>,
    /// This turn's tools.
    pub tools: ToolTally,
    /// The `tool_use` id of the tool shown as running (`Agent::tool`), until its result.
    pub tool_id: Option<String>,
    /// The last assistant text, for the finished-turn preview.
    pub last_text: String,
    /// When an interrupt was requested, until its `result` comes.
    pub interrupting: Option<tokio::time::Instant>,
    /// Inputs sent and not yet taken up by a turn. Claude Code echoes each input it takes
    /// (`--replay-user-messages`): inputs sent mid-turn may be folded into the running turn
    /// (echoed before its `result`) or run as a turn of their own afterwards. Without session
    /// states, a `result` ends the session's work only when every sent input has been echoed
    /// (live rehearsal, 2026-11-06: three inputs, one turn, one `result`).
    pub queued: usize,
    /// This process has echoed an input. Without echoes (a stream without
    /// `--replay-user-messages`), each `result` is taken to answer one input instead.
    pub replays_seen: bool,
    /// The stream reports `session_state_changed`. Then its `idle` is what ends the session's
    /// work, and the counts above only fill in until it comes: an input Claude Code never echoes
    /// (one an interrupt dropped, say) can no longer keep the session working (task #62).
    pub states_seen: bool,
    /// A `result` came while states are reported: how it ended, kept for the `idle` after it.
    pub ended: Option<Ended>,
}

/// How the last `result` ended, for the end of the session's work at `idle`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ended {
    /// It was interrupted.
    pub interrupted: bool,
    /// It ended with an error.
    pub errored: bool,
}

impl Turn {
    /// Whether the session is busy: in a turn or with background work left.
    pub fn busy(&self) -> bool {
        self.running || !self.background.is_empty()
    }

    /// Dovetail sent an input: a turn runs, now or after the current one.
    pub fn input_sent(&mut self) {
        self.running = true;
        self.queued += 1;
    }

    /// Claude Code echoed one of Dovetail's inputs: it belongs to the running turn.
    pub fn input_replayed(&mut self) {
        self.replays_seen = true;
        self.queued = self.queued.saturating_sub(1);
    }

    /// Clears what belongs to one turn when its `result` arrives. Without session states, the
    /// session stays running while an input it was sent has not been taken up yet (stream rule
    /// 2); with them it stays running until `idle`, which follows at once when nothing is
    /// queued.
    pub fn end(&mut self) {
        if !self.replays_seen {
            self.queued = self.queued.saturating_sub(1);
        }
        if !self.states_seen {
            self.running = self.queued > 0;
        }
        self.clear_turn();
    }

    /// `session_state_changed`. Returns true when this ends a running session's turn work.
    pub fn state(&mut self, state: dovetail_driver::SessionState) -> bool {
        self.states_seen = true;
        match state {
            dovetail_driver::SessionState::Running
            | dovetail_driver::SessionState::RequiresAction => {
                self.running = true;
                false
            }
            dovetail_driver::SessionState::Idle => {
                let was = self.running;
                // Nothing is queued once Claude Code is idle; any input it did not echo is gone.
                self.running = false;
                self.queued = 0;
                self.clear_turn();
                was
            }
        }
    }

    /// The full list of running background tasks.
    pub fn background_changed(&mut self, ids: Vec<String>) {
        self.background = ids;
    }

    /// A background task reported its end (`task_notification` with a terminal status). The list
    /// that follows says the same; this covers a list that never comes.
    pub fn task_ended(&mut self, id: &str) {
        self.background.retain(|t| t != id);
    }

    /// Whether the interrupt asked for has gone unanswered past [`INTERRUPT_TIMEOUT`].
    pub fn interrupt_overdue(&self, now: tokio::time::Instant) -> bool {
        self.interrupting
            .is_some_and(|at| now >= at + INTERRUPT_TIMEOUT)
    }

    /// The interrupt was never answered: nothing is running as far as Dovetail can tell.
    pub fn abandon(&mut self) {
        self.running = false;
        self.queued = 0;
        self.clear_turn();
    }

    fn clear_turn(&mut self) {
        self.streaming = None;
        self.tools = ToolTally::default();
        self.tool_id = None;
        self.interrupting = None;
    }
}

/// Whether a `task_notification` status means the task is over.
pub fn task_status_terminal(status: &str) -> bool {
    matches!(
        status,
        "completed" | "failed" | "killed" | "stopped" | "cancelled" | "error"
    )
}

/// What decides the status a session shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusInputs {
    /// A slice waiting for its worktree.
    pub setting_up: bool,
    /// An inbox item holds it (a permission request).
    pub needs_you: bool,
    /// In a turn, or with background tasks left.
    pub busy: bool,
    /// Its last session failed and nothing has run since.
    pub failed: bool,
}

impl StatusInputs {
    /// The status, most urgent first.
    pub fn status(self) -> AgentStatus {
        if self.setting_up {
            AgentStatus::SettingUp
        } else if self.needs_you {
            AgentStatus::NeedsYou
        } else if self.busy {
            AgentStatus::Working
        } else if self.failed {
            AgentStatus::Error
        } else {
            AgentStatus::Idle
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_round_trip_through_the_cli_names() {
        for mode in [
            PermissionMode::Auto,
            PermissionMode::AcceptEdits,
            PermissionMode::Manual,
        ] {
            assert_eq!(from_cli(to_cli(mode).as_cli()), Some(mode));
        }
        assert_eq!(from_cli("default"), Some(PermissionMode::Manual));
        assert_eq!(from_cli("plan"), Some(PermissionMode::Manual));
        assert_eq!(from_cli("bogus"), None);
    }

    #[test]
    fn the_tally_folds_repeats() {
        let mut tally = ToolTally::default();
        for name in ["Bash", "Read", "Bash", "mcp__dovetail__core_ask_user"] {
            tally.add(name);
        }
        assert_eq!(tally.line(), "Bash ×2 · Read · core_ask_user");
    }

    #[test]
    fn with_states_a_result_keeps_running_until_idle_and_idle_drops_unechoed_inputs() {
        use dovetail_driver::SessionState::{Idle, Running};
        let mut turn = Turn::default();
        assert!(!turn.state(Running));
        turn.input_sent();
        turn.input_sent();
        turn.input_replayed();
        turn.end();
        assert!(turn.busy(), "a result alone does not end the work");
        assert!(turn.state(Idle));
        assert!(!turn.busy());
        assert_eq!(turn.queued, 0);
        assert!(!turn.state(Idle), "a second idle ends nothing");
    }

    #[test]
    fn without_states_the_input_count_decides() {
        let mut turn = Turn::default();
        turn.input_sent();
        turn.input_sent();
        turn.input_replayed();
        turn.end();
        assert!(turn.busy(), "one input still waits");
        turn.input_replayed();
        turn.end();
        assert!(!turn.busy());
    }

    #[test]
    fn a_terminal_task_notification_clears_its_background_entry() {
        let mut turn = Turn::default();
        turn.background_changed(vec!["b1".into(), "b2".into()]);
        turn.task_ended("b1");
        assert!(turn.busy());
        turn.task_ended("b2");
        assert!(!turn.busy());
        assert!(task_status_terminal("failed") && task_status_terminal("killed"));
        assert!(!task_status_terminal("running"));
    }

    #[test]
    fn an_unanswered_interrupt_is_overdue_after_the_timeout() {
        let start = tokio::time::Instant::now();
        let mut turn = Turn::default();
        turn.input_sent();
        assert!(!turn.interrupt_overdue(start + INTERRUPT_TIMEOUT));
        turn.interrupting = Some(start);
        assert!(!turn.interrupt_overdue(start + INTERRUPT_TIMEOUT / 2));
        assert!(turn.interrupt_overdue(start + INTERRUPT_TIMEOUT));
        turn.abandon();
        assert!(!turn.busy());
        assert!(turn.interrupting.is_none());
    }
}
