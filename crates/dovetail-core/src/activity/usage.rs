//! Usage limits and the model in use (task #16, task #46).
//!
//! Every Claude turn's `rate_limit_event` carries a 5-hour and a weekly window, parsed by the
//! driver. Limits are per account, so the core keeps the latest per Claude home (profile,
//! ADR 0009) and shows the project's. Here the driver's windows become the API's: reset times in
//! milliseconds, the status word as [`UsageStatus`]. The model comes from `system/init` and
//! main-thread assistant messages.
//!
//! For the `:usage` menu, [`Core::load_usage`] (`Command::LoadUsage`) probes every registered
//! driver in [`crate::Drivers`] concurrently via `SessionDriver::usage` and emits
//! [`Event::UsageLoaded`] in [`DriverKind::ALL`] order.

use std::path::PathBuf;

use dovetail_api::Event;
use dovetail_api::activity::status::{
    DriverUsage, StatusEvent, UsageLimits, UsageStatus, UsageWindow,
};
use dovetail_api::agents::{
    agent::{AgentId, HOME_AGENT},
    model::DriverKind,
};
use dovetail_driver::{ModelUsage, RateLimitInfo, RateLimitWindow, UsageQuery};

use crate::engine::screens::ScreenId;
use crate::engine::{Core, Input};
use crate::sessions::state::Ended;
use crate::storage::{LimitRecord, TurnEnd, TurnRecord};

/// The account name usage is saved under when no profile names it. An email never is one.
pub(crate) const DEFAULT_ACCOUNT: &str = "default";

/// The API's view of a `rate_limit_event`. `None` when it carries neither window.
pub(crate) fn from_rate_limit(info: &RateLimitInfo) -> Option<UsageLimits> {
    let usage = UsageLimits {
        five_hour: info.five_hour.as_ref().map(window),
        seven_day: info.seven_day.as_ref().map(window),
    };
    (usage.five_hour.is_some() || usage.seven_day.is_some()).then_some(usage)
}

fn window(w: &RateLimitWindow) -> UsageWindow {
    UsageWindow {
        utilization: w.utilization,
        resets_at_ms: w.resets_at_s.map(|s| s.saturating_mul(1_000)),
        status: UsageStatus::from_word(&w.status),
    }
}

/// `next` over `current`: a window the event leaves out keeps its last value.
fn merged(current: &UsageLimits, next: UsageLimits) -> UsageLimits {
    UsageLimits {
        five_hour: next.five_hour.or_else(|| current.five_hour.clone()),
        seven_day: next.seven_day.or_else(|| current.seven_day.clone()),
    }
}

impl Core {
    /// Agent `agent`'s session reported its usage limits: keep them for its Claude home, and
    /// tell the UI if they are the project's and anything changed.
    pub(crate) fn on_rate_limit(&mut self, agent: &AgentId, info: &RateLimitInfo) {
        let Some(next) = from_rate_limit(info) else {
            return;
        };
        let home = self.home_of(agent);
        let reported = next.clone();
        let current = self.activity.usage.get(&home).cloned().unwrap_or_default();
        let usage = merged(&current, next);
        if usage == current {
            return;
        }
        self.activity.usage.insert(home.clone(), usage.clone());
        // Only what this event says: a window it leaves out may be old by now.
        self.record_claude_limits(agent, &reported);
        if home == self.current_home_dir() {
            self.emit(Event::Status(StatusEvent::UsageChanged(usage)));
        }
    }

    /// The project's usage limits: those of its Claude home.
    pub(crate) fn current_usage(&self) -> UsageLimits {
        self.activity
            .usage
            .get(&self.current_home_dir())
            .cloned()
            .unwrap_or_default()
    }

    /// The Claude home this project's sessions run under (the default home if its profile is
    /// unusable: nothing runs then anyway).
    pub(crate) fn current_home_dir(&self) -> PathBuf {
        self.sessions
            .claude
            .as_ref()
            .map_or_else(|_| crate::profile::default_dir(), |h| h.dir.clone())
    }

    /// The project's profile name, for the header.
    pub(crate) fn profile_name(&self) -> Option<String> {
        self.sessions
            .claude
            .as_ref()
            .ok()
            .and_then(|h| h.name.clone())
    }

    /// The email of the account the project's sessions run under, for the header.
    pub(crate) fn account(&self) -> Option<String> {
        self.sessions
            .claude
            .as_ref()
            .ok()
            .and_then(|h| h.account.clone())
    }

    /// Home's own profile name and account email (`[home].profile`), for the usage row while
    /// Home is in view.
    pub(crate) fn home_label(&self) -> (Option<String>, Option<String>) {
        match self.claude_home_for(&AgentId(dovetail_api::agent::HOME_AGENT.into())) {
            Ok(h) => (h.name, h.account),
            Err(_) => (None, None),
        }
    }

    /// The Claude home agent `id` ran under: recorded at launch; before that, or for a row from
    /// before profiles, the default home.
    pub(crate) fn home_of(&self, id: &AgentId) -> PathBuf {
        self.agents
            .rows
            .get(id)
            .and_then(|r| r.claude_home.clone())
            .unwrap_or_else(crate::profile::default_dir)
    }

    /// The folder a short-lived driver query (usage, model list) runs in.
    pub(crate) fn query_cwd(&self) -> std::path::PathBuf {
        self.tracking
            .project
            .first_repo_path()
            .unwrap_or_else(|| self.tracking.project.coordinator_folder(&self.paths))
    }

    /// Reads each registered driver's usage limits concurrently on the runtime and sends the
    /// reports back in [`DriverKind::ALL`] order (task #46).
    pub(crate) fn load_usage(&self) {
        let cwd = self.query_cwd();
        let claude_env = match &self.sessions.claude {
            Ok(home) if home.explicit => vec![(
                "CLAUDE_CONFIG_DIR".to_owned(),
                home.dir.to_string_lossy().into_owned(),
            )],
            _ => Vec::new(),
        };
        let queries: Vec<_> = DriverKind::ALL
            .into_iter()
            .filter_map(|kind| {
                let driver = self.options.drivers.get(kind)?.clone();
                let env = if kind == DriverKind::Claude {
                    claude_env.clone()
                } else {
                    Vec::new()
                };
                Some((
                    kind,
                    driver,
                    UsageQuery {
                        cwd: cwd.clone(),
                        env,
                    },
                ))
            })
            .collect();
        let (inputs, asker) = (self.inputs.clone(), self.screens.asker);
        tokio::spawn(async move {
            let handles: Vec<_> = queries
                .into_iter()
                .map(|(kind, driver, query)| {
                    (kind, tokio::spawn(async move { driver.usage(query).await }))
                })
                .collect();
            let mut reports = Vec::with_capacity(handles.len());
            for (kind, handle) in handles {
                let report = match handle.await {
                    Ok(report) => report,
                    Err(e) => DriverUsage::failed(kind, e.to_string()),
                };
                reports.push(report);
            }
            let _ = inputs.send(Input::UsageLoaded { asker, reports });
        });
    }

    /// Receives usage reports from `:usage` or background refreshes, caching agy quota (task #58).
    pub(crate) fn on_usage_loaded(&mut self, asker: Option<ScreenId>, reports: Vec<DriverUsage>) {
        for report in &reports {
            self.record_reported_limits(report);
            if report.driver == DriverKind::Agy {
                self.activity.agy_usage_in_flight = false;
                self.activity.agy_usage = Some(report.clone());
                if !report.failed {
                    self.activity.agy_usage_last_refreshed = Some(tokio::time::Instant::now());
                }
            }
        }
        self.emit_for(asker, Event::Status(StatusEvent::UsageLoaded(reports)));
    }

    /// The project usage is saved under: the open one, or `home` for Home and its agent.
    pub(crate) fn usage_project(&self, agent: Option<&AgentId>) -> String {
        if self.tracking.project.is_home() || agent.is_some_and(|a| a.0 == HOME_AGENT) {
            HOME_AGENT.to_owned()
        } else {
            self.tracking.project.key().to_owned()
        }
    }

    /// Saves what a turn of `agent` used to `usage.db`: a row for each of `models`.
    pub(crate) fn record_turn(
        &self,
        agent: &AgentId,
        account: String,
        models: Vec<ModelUsage>,
        ended: Ended,
    ) {
        let Some(row) = self.agents.rows.get(agent).filter(|_| !models.is_empty()) else {
            return;
        };
        let turn = TurnRecord {
            project: self.usage_project(Some(agent)),
            agent: agent.clone(),
            kind: row.agent.kind,
            driver: row.agent.driver,
            account,
            models,
            ended: match ended {
                Ended {
                    interrupted: true, ..
                } => TurnEnd::Interrupted,
                Ended { errored: true, .. } => TurnEnd::Error,
                Ended { .. } => TurnEnd::Ok,
            },
        };
        self.persist("a turn's usage", self.db.record_turn(turn));
    }

    /// Saves the limits a turn of `agent` reported.
    fn record_claude_limits(&self, agent: &AgentId, usage: &UsageLimits) {
        let account = self
            .sessions
            .live
            .get(agent)
            .map_or_else(|| DEFAULT_ACCOUNT.to_owned(), |l| l.account.clone());
        // Named as `:usage`'s report names them.
        let limits = [("5-hour", &usage.five_hour), ("Weekly", &usage.seven_day)]
            .into_iter()
            .filter_map(|(name, window)| {
                let window = window.as_ref()?;
                Some(LimitRecord {
                    driver: DriverKind::Claude,
                    account: account.clone(),
                    name: name.to_owned(),
                    used_fraction: window.utilization,
                    resets_at_ms: window.resets_at_ms,
                })
            })
            .collect();
        self.persist("usage limits", self.db.record_limits(limits));
    }

    /// Saves the limits of a report: agy's, or Claude Code's answer to `:usage`. A failed one
    /// has none.
    fn record_reported_limits(&self, report: &DriverUsage) {
        let account = match (&report.driver, &self.sessions.claude) {
            (DriverKind::Claude, Ok(home)) => home.label(),
            _ => DEFAULT_ACCOUNT,
        };
        let limits: Vec<_> = report
            .groups
            .iter()
            .flat_map(|g| g.windows.iter().map(move |w| (g, w)))
            .map(|(group, window)| LimitRecord {
                driver: report.driver,
                account: account.to_owned(),
                name: match report.driver {
                    DriverKind::Claude => window.name.clone(),
                    // Each agy pool of models has windows of its own.
                    DriverKind::Agy => format!("{}: {}", group.name, window.name),
                },
                used_fraction: window.used_fraction,
                resets_at_ms: window.resets_at_ms,
            })
            .collect();
        if !limits.is_empty() {
            self.persist("usage limits", self.db.record_limits(limits));
        }
    }

    /// Throttled background refresh of agy usage (task #58).
    pub(crate) fn refresh_agy_usage(&mut self) {
        let Some(driver) = self.options.drivers.get(DriverKind::Agy).cloned() else {
            return;
        };
        if self.activity.agy_usage_in_flight {
            return;
        }
        if self
            .activity
            .agy_usage_last_refreshed
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3 * 60))
        {
            return;
        }
        self.activity.agy_usage_in_flight = true;
        let cwd = self.query_cwd();
        let query = UsageQuery {
            cwd,
            env: Vec::new(),
        };
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            let report = driver.usage(query).await;
            let _ = inputs.send(Input::UsageLoaded {
                asker: None,
                reports: vec![report],
            });
        });
    }

    /// The session reported its model. Claude Code's own placeholder messages (`<synthetic>`)
    /// are not a model.
    pub(crate) fn set_model(&mut self, agent: &AgentId, model: Option<&str>) {
        let Some(model) = model.filter(|m| !m.is_empty() && !m.starts_with('<')) else {
            return;
        };
        self.update_agent(agent, |row| {
            if row.agent.model.as_deref() != Some(model) {
                row.agent.model = Some(model.to_owned());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_driver::DriverEvent;
    use serde_json::{Value, json};

    /// The first `rate_limit_event` of a recorded fixture, through the driver's parser.
    fn fixture_info() -> RateLimitInfo {
        first_rate_limit(include_str!(
            "../../../dovetail-driver/tests/fixtures/flags.ndjson"
        ))
    }

    fn first_rate_limit(text: &str) -> RateLimitInfo {
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|l| l.get("msg").cloned())
            .flat_map(dovetail_driver::parse::map_value)
            .find_map(|e| match e {
                DriverEvent::RateLimit(info) => Some(info),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// A `rate_limit_info`, through the driver's parser.
    fn info(rate_limit_info: Value) -> RateLimitInfo {
        let line = json!({"type": "rate_limit_event", "rate_limit_info": rate_limit_info});
        match dovetail_driver::parse::map_value(line).pop() {
            Some(DriverEvent::RateLimit(info)) => info,
            _ => RateLimitInfo::default(),
        }
    }

    #[test]
    fn parses_both_windows_from_a_fixture() {
        let usage = from_rate_limit(&fixture_info());
        assert_eq!(
            usage,
            Some(UsageLimits {
                five_hour: Some(UsageWindow {
                    utilization: 0.13,
                    resets_at_ms: Some(1_793_584_200_000),
                    status: UsageStatus::Allowed,
                }),
                seven_day: Some(UsageWindow {
                    utilization: 0.17,
                    resets_at_ms: Some(1_794_128_400_000),
                    status: UsageStatus::Allowed,
                }),
            })
        );
    }

    #[test]
    fn an_unknown_status_word_still_parses() {
        let usage = from_rate_limit(&info(json!({
            "unifiedWindows": {"five_hour": {"utilization": 0.5, "status": "throttled_soon"}}
        })));
        let five = usage.and_then(|u| u.five_hour);
        assert_eq!(five.as_ref().map(|w| w.status), Some(UsageStatus::Unknown));
        assert_eq!(five.and_then(|w| w.resets_at_ms), None);
    }

    #[test]
    fn info_without_windows_is_ignored_and_missing_windows_keep_their_value() {
        assert_eq!(from_rate_limit(&info(json!({"status": "allowed"}))), None);
        let full = from_rate_limit(&fixture_info()).unwrap_or_default();
        let only_5h = from_rate_limit(&info(json!({
            "unifiedWindows": {"five_hour": {"utilization": 0.5, "resetsAt": 1, "status": "allowed"}}
        })))
        .unwrap_or_default();
        let m = merged(&full, only_5h);
        assert_eq!(m.five_hour.map(|w| w.utilization), Some(0.5));
        assert_eq!(m.seven_day, full.seven_day);
    }

    /// Task #26: Claude Code 2.1.319's week-only event updates the week and keeps the last 5h.
    #[test]
    fn a_week_only_event_keeps_the_earlier_5h_window() {
        let week_only = first_rate_limit(include_str!(
            "../../../dovetail-driver/tests/fixtures/rate_limit_week_only.ndjson"
        ));
        let next = from_rate_limit(&week_only).unwrap_or_default();
        assert_eq!(next.five_hour, None);
        assert_eq!(next.seven_day.as_ref().map(|w| w.utilization), Some(0.06));
        let full = from_rate_limit(&fixture_info()).unwrap_or_default();
        let m = merged(&full, next);
        assert_eq!(m.five_hour, full.five_hour);
        assert_eq!(m.seven_day.map(|w| w.utilization), Some(0.06));
    }
}
