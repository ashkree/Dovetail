//! What went wrong, for `usage.db` (`docs/plan/logging-and-usage.md`): each kind is recorded
//! where it is noticed, once. Only the kind and the exit are kept; the text stays in Needs you
//! and the chat.

use dovetail_api::activity::status::{UsageStatus, UsageWindow};
use dovetail_api::agents::{agent::AgentId, model::DriverKind};
use dovetail_driver::ExitInfo;

use crate::engine::Core;
use crate::storage::{ProblemKind, ProblemRecord, now_ms};

impl Core {
    /// Records a problem of `agent`'s, or of the app's own (`None`). `exit`: how its process
    /// ended, when it did.
    pub(crate) fn record_problem(
        &self,
        agent: Option<&AgentId>,
        kind: ProblemKind,
        exit: Option<&ExitInfo>,
    ) {
        let problem = ProblemRecord {
            project: self.usage_project(agent),
            agent: agent.cloned(),
            kind,
            code: exit.and_then(|e| e.code),
            signal: exit.and_then(|e| e.signal),
        };
        self.persist("a problem", self.db.record_problem(problem));
    }

    /// The last crash recorded of `agent` turned out to be an out-of-memory kill.
    pub(crate) fn crash_was_oom(&self, agent: &AgentId) {
        let project = self.usage_project(Some(agent));
        self.persist("a problem", self.db.crash_was_oom(project, agent.clone()));
    }

    /// Records a turn of `agent`'s that ended with an error: as the limit it ran into when Claude
    /// Code says its account is over one, since that is the reason.
    pub(crate) fn record_failed_turn(&self, agent: &AgentId) {
        let now = now_ms();
        let over = |w: &Option<UsageWindow>| {
            w.as_ref().is_some_and(|w| {
                w.status == UsageStatus::Rejected && w.resets_at_ms.is_none_or(|at| at > now)
            })
        };
        let claude = self
            .agents
            .rows
            .get(agent)
            .is_some_and(|r| r.agent.driver == DriverKind::Claude);
        let limits = self.activity.usage.get(&self.home_of(agent));
        let limited = claude && limits.is_some_and(|u| over(&u.five_hour) || over(&u.seven_day));
        let kind = if limited {
            ProblemKind::LimitReached
        } else {
            ProblemKind::TurnFailed
        };
        self.record_problem(Some(agent), kind, None);
    }
}
