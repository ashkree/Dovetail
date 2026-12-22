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

/// How long Dovetail waits on a session before taking a turn as over (task #62).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnTimeouts {
    /// How long a session may stay silent after an interrupt before its turn is taken as over.
    /// Counted from the later of the interrupt and the stream's last event: Claude Code answers
    /// an interrupt with the turn's `result` once the tool it is in gives way, which a long tool
    /// call can delay, so a session still writing is never given up on.
    pub interrupt: std::time::Duration,
    /// How long after its last background task ended a session with no turn running may take
    /// to start the turn Claude Code starts for the task's end, before its work is taken as
    /// over without one.
    pub background_grace: std::time::Duration,
    /// How long an input sent to an idle session may wait to be taken up (a `running`, its
    /// echo, an `init`, a line of the session's own turn, a `result`) before it is taken as
    /// dropped and the session as idle. Counted from the later of the send (or the stale `idle`
    /// read after it) and the stream's last event. Claude Code can be silent a while before a
    /// turn writes anything (a `UserPromptSubmit` hook, a cold `--resume` of a long
    /// transcript), so this is generous: a wrong guess costs little, since the next line of
    /// the turn shows it working again, while a dropped input shows working only this long.
    pub input_pickup: std::time::Duration,
}

impl Default for TurnTimeouts {
    fn default() -> Self {
        Self {
            interrupt: std::time::Duration::from_secs(15),
            background_grace: std::time::Duration::from_secs(5),
            input_pickup: std::time::Duration::from_secs(30),
        }
    }
}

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
    /// When the stream last wrote anything, for the interrupt timeout.
    pub last_event: Option<tokio::time::Instant>,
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
    /// Inputs sent since the last `result` or `running`. An `idle` read while any is pending was
    /// written before Claude Code took them up: it must not drop them or end the work.
    pub sent_unseen: usize,
    /// When the last background task ended with no turn running: the work ends if no turn has
    /// started [`TurnTimeouts::background_grace`] later.
    pub background_ended_at: Option<tokio::time::Instant>,
    /// The turn was given up on (an interrupt never answered, [`Self::abandon`]; an input never
    /// taken up, [`Self::pickup_missed`]) and no `idle` or `running` has come since: only then
    /// may a late line or `result` of it turn running back on.
    pub given_up: bool,
    /// When an input was sent to a session known to be idle, or a stale `idle` was read after
    /// one: until Claude Code takes it up, the session is idle again
    /// [`TurnTimeouts::input_pickup`] after the stream goes quiet (an input it dropped).
    pub awaiting_pickup: Option<tokio::time::Instant>,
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
    pub fn input_sent(&mut self, now: tokio::time::Instant) {
        // Only an idle session can drop an input unseen. Without session states no `idle`
        // would end the wait anyway (the input count decides, stream rule 2); mid-turn the
        // input folds into the running turn or waits for a `running` after it, and an `idle`
        // read before that arms the deadline itself (`state`).
        if self.states_seen && !self.running {
            self.awaiting_pickup = Some(now);
        }
        self.started();
        self.queued += 1;
        self.sent_unseen += 1;
    }

    /// A turn runs (an input sent, `init`, `running`).
    pub fn started(&mut self) {
        self.running = true;
        self.background_ended_at = None;
    }

    /// The stream wrote a line (any origin).
    pub fn heard(&mut self, now: tokio::time::Instant) {
        self.last_event = Some(now);
    }

    /// The session's own turn did something (an `init`, an input's echo, text, a tool, a tool
    /// result). Any input waiting is taken up. After a turn given up on ([`Self::given_up`]) it
    /// means that turn still runs, until its `idle`. Otherwise a line read while idle (trailing
    /// output, a replay on resume) must not hold the session working: no further `idle` would
    /// come to end it. Returns true when this turned running back on.
    pub fn active(&mut self) -> bool {
        self.awaiting_pickup = None;
        if !(self.states_seen && self.given_up) {
            return false;
        }
        let revived = !self.running;
        self.started();
        revived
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
        if self.states_seen {
            // A turn given up on ran after all: its `idle` follows. A `result` after a plain
            // `idle` is a stray and changes nothing.
            if self.given_up {
                self.started();
            }
        } else {
            self.running = self.queued > 0;
        }
        self.sent_unseen = 0;
        self.awaiting_pickup = None;
        self.clear_turn();
    }

    /// `session_state_changed`. Returns true when this ends a running session's turn work.
    pub fn state(
        &mut self,
        state: dovetail_driver::SessionState,
        now: tokio::time::Instant,
    ) -> bool {
        self.states_seen = true;
        match state {
            dovetail_driver::SessionState::Running
            | dovetail_driver::SessionState::RequiresAction => {
                self.started();
                self.sent_unseen = 0;
                self.given_up = false;
                self.awaiting_pickup = None;
                false
            }
            dovetail_driver::SessionState::Idle if self.sent_unseen > 0 => {
                // Written before Claude Code read the inputs sent since: they start a turn of
                // their own, announced by `running`. Should it never come (an input dropped),
                // the pickup deadline ends the work.
                self.sent_unseen = 0;
                self.given_up = false;
                self.awaiting_pickup = Some(now);
                false
            }
            dovetail_driver::SessionState::Idle => {
                self.given_up = false;
                self.settle()
            }
        }
    }

    /// Nothing runs: the turn is over and nothing is queued (any input Claude Code did not echo
    /// is gone). Returns whether a turn was running.
    fn settle(&mut self) -> bool {
        let was = self.running;
        self.running = false;
        self.queued = 0;
        self.sent_unseen = 0;
        self.awaiting_pickup = None;
        self.clear_turn();
        was
    }

    /// When an input waiting to be taken up is taken as dropped.
    pub fn pickup_deadline(&self, timeouts: &TurnTimeouts) -> Option<tokio::time::Instant> {
        self.awaiting_pickup
            .map(|at| at.max(self.last_event.unwrap_or(at)) + timeouts.input_pickup)
    }

    /// Claude Code never took up an input sent while it was idle: it is idle still, unless a
    /// line of the turn shows up after all ([`Self::active`]). Returns whether a turn was shown
    /// running.
    pub fn pickup_missed(&mut self) -> bool {
        let was = self.settle();
        self.given_up = true;
        was
    }

    /// The full list of running background tasks.
    pub fn background_changed(&mut self, ids: Vec<String>, now: tokio::time::Instant) {
        let had = !self.background.is_empty();
        self.background = ids;
        self.after_background_change(had, now);
    }

    /// A background task reported its end (`task_notification` with a terminal status). The list
    /// that follows says the same; this covers a list that never comes.
    pub fn task_ended(&mut self, id: &str, now: tokio::time::Instant) {
        let had = !self.background.is_empty();
        self.background.retain(|t| t != id);
        self.after_background_change(had, now);
    }

    fn after_background_change(&mut self, had: bool, now: tokio::time::Instant) {
        if !self.background.is_empty() {
            self.background_ended_at = None;
        } else if had && !self.running {
            self.background_ended_at = Some(now);
        }
    }

    /// When the interrupt asked for is given up on: [`TurnTimeouts::interrupt`] after the later
    /// of the interrupt and the stream's last line.
    pub fn interrupt_deadline(&self, timeouts: &TurnTimeouts) -> Option<tokio::time::Instant> {
        self.interrupting
            .map(|at| at.max(self.last_event.unwrap_or(at)) + timeouts.interrupt)
    }

    /// When the work ends with no turn started after the last background task ended.
    pub fn background_deadline(&self, timeouts: &TurnTimeouts) -> Option<tokio::time::Instant> {
        self.background_ended_at
            .map(|at| at + timeouts.background_grace)
    }

    /// The interrupt was never answered: nothing is running as far as Dovetail can tell. Any
    /// later line of the turn turns it back on ([`Self::active`], [`Self::end`]).
    pub fn abandon(&mut self) {
        self.settle();
        self.ended = None;
        self.given_up = true;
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

    fn now() -> tokio::time::Instant {
        tokio::time::Instant::now()
    }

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
        assert!(!turn.state(Running, now()));
        turn.input_sent(now());
        turn.input_sent(now());
        turn.input_replayed();
        turn.end();
        assert!(turn.busy(), "a result alone does not end the work");
        assert!(turn.state(Idle, now()));
        assert!(!turn.busy());
        assert_eq!(turn.queued, 0);
        assert!(!turn.state(Idle, now()), "a second idle ends nothing");
    }

    #[test]
    fn without_states_the_input_count_decides() {
        let mut turn = Turn::default();
        turn.input_sent(now());
        turn.input_sent(now());
        turn.input_replayed();
        turn.end();
        assert!(turn.busy(), "one input still waits");
        turn.input_replayed();
        turn.end();
        assert!(!turn.busy());
    }

    #[test]
    fn a_terminal_task_notification_clears_its_background_entry() {
        let now = tokio::time::Instant::now();
        let mut turn = Turn::default();
        turn.background_changed(vec!["b1".into(), "b2".into()], now);
        turn.task_ended("b1", now);
        assert!(turn.busy());
        turn.task_ended("b2", now);
        assert!(!turn.busy());
        assert!(task_status_terminal("failed") && task_status_terminal("killed"));
        assert!(!task_status_terminal("running"));
    }

    #[test]
    fn the_last_background_task_ending_with_no_turn_starts_the_grace_and_a_turn_cancels_it() {
        let now = tokio::time::Instant::now();
        let timeouts = TurnTimeouts::default();
        let mut turn = Turn::default();
        turn.background_changed(vec!["b1".into()], now);
        assert_eq!(turn.background_deadline(&timeouts), None);
        turn.task_ended("b1", now);
        assert_eq!(
            turn.background_deadline(&timeouts),
            Some(now + timeouts.background_grace)
        );
        turn.background_changed(Vec::new(), now);
        turn.started();
        assert_eq!(turn.background_deadline(&timeouts), None);
        // Inside a turn the turn's own end decides.
        turn.background_changed(vec!["b2".into()], now);
        turn.background_changed(Vec::new(), now);
        assert_eq!(turn.background_deadline(&timeouts), None);
    }

    #[test]
    fn an_interrupt_is_given_up_on_only_after_the_stream_goes_quiet() {
        let start = tokio::time::Instant::now();
        let timeouts = TurnTimeouts::default();
        let mut turn = Turn::default();
        turn.input_sent(now());
        assert_eq!(turn.interrupt_deadline(&timeouts), None);
        turn.interrupting = Some(start);
        assert_eq!(
            turn.interrupt_deadline(&timeouts),
            Some(start + timeouts.interrupt)
        );
        let later = start + timeouts.interrupt / 2;
        turn.heard(later);
        assert_eq!(
            turn.interrupt_deadline(&timeouts),
            Some(later + timeouts.interrupt),
            "a line after the interrupt re-arms it"
        );
        turn.ended = Some(Ended::default());
        turn.abandon();
        assert!(!turn.busy());
        assert!(turn.interrupting.is_none() && turn.ended.is_none());
    }

    #[test]
    fn a_late_line_after_an_abandoned_interrupt_turns_running_back_on() {
        use dovetail_driver::SessionState::{Idle, Running};
        let mut turn = Turn::default();
        turn.state(Running, now());
        turn.abandon();
        assert!(turn.active());
        assert!(turn.busy());
        turn.abandon();
        turn.end();
        assert!(turn.busy(), "a late result: its idle follows");
        assert!(turn.state(Idle, now()));
        assert!(!turn.busy());
    }

    #[test]
    fn after_a_plain_idle_late_lines_and_results_change_nothing() {
        use dovetail_driver::SessionState::{Idle, Running};
        let mut turn = Turn::default();
        turn.state(Running, now());
        turn.input_sent(now());
        turn.end();
        assert!(turn.state(Idle, now()));
        assert!(!turn.active());
        turn.end();
        assert!(!turn.busy());
    }

    #[test]
    fn an_input_never_taken_up_after_a_stale_idle_times_out() {
        use dovetail_driver::SessionState::{Idle, Running};
        let timeouts = TurnTimeouts::default();
        let start = now();
        let mut turn = Turn::default();
        turn.state(Running, start);
        turn.end();
        turn.input_sent(start);
        assert_eq!(turn.pickup_deadline(&timeouts), None, "sent while running");
        assert!(!turn.state(Idle, start));
        assert_eq!(
            turn.pickup_deadline(&timeouts),
            Some(start + timeouts.input_pickup)
        );
        assert!(turn.pickup_missed());
        assert!(!turn.busy());
        assert!(turn.active(), "a line after all: the input was taken up");
        assert!(turn.busy());
        assert!(turn.state(Idle, start));
        assert!(!turn.active(), "a plain idle again");
        // Sent while idle: armed at once, cleared by `running`.
        turn.input_sent(start);
        assert!(turn.pickup_deadline(&timeouts).is_some());
        turn.state(Running, start);
        assert_eq!(turn.pickup_deadline(&timeouts), None);
    }

    #[test]
    fn without_states_a_stray_line_does_not_hold_the_session() {
        let mut turn = Turn::default();
        assert!(!turn.active());
        assert!(!turn.busy());
    }

    #[test]
    fn an_idle_written_before_a_fresh_input_was_read_keeps_it() {
        use dovetail_driver::SessionState::{Idle, Running};
        let mut turn = Turn::default();
        turn.state(Running, now());
        turn.input_sent(now());
        turn.input_replayed();
        turn.end();
        turn.ended = Some(Ended::default());
        // The idle after that result is read only after the next input went out.
        turn.input_sent(now());
        assert!(!turn.state(Idle, now()), "a stale idle ends nothing");
        assert!(turn.busy());
        assert_eq!(turn.queued, 1);
        assert!(turn.awaiting_pickup.is_some());
        turn.state(Running, now());
        turn.input_replayed();
        turn.end();
        assert!(turn.state(Idle, now()));
        assert!(!turn.busy());
    }

    #[test]
    fn a_line_of_the_turn_takes_the_input_up_and_lines_push_the_deadline() {
        use dovetail_driver::SessionState::Idle;
        let timeouts = TurnTimeouts::default();
        let start = now();
        let mut turn = Turn::default();
        turn.state(Idle, start);
        turn.input_sent(start);
        let later = start + timeouts.input_pickup / 2;
        turn.heard(later);
        assert_eq!(
            turn.pickup_deadline(&timeouts),
            Some(later + timeouts.input_pickup),
            "counted from the stream's last line"
        );
        assert!(!turn.active(), "already running");
        assert_eq!(turn.pickup_deadline(&timeouts), None);
        assert!(turn.busy());
    }
}
