//! `config.toml` changed while Dovetail runs (task #59): an agent's `config_propose` the user
//! approved, or the user's own edit, seen by a file watcher. The new settings replace the
//! running ones at once; memory caps reach running sessions through `systemctl set-property`;
//! what only a restart can change is said so. A file that does not parse never replaces the
//! running config: a warning says why until it is fixed.

use std::path::PathBuf;
use std::time::Duration;

use dovetail_api::Event;
use dovetail_api::activity::{
    ActivityKind,
    inbox::{CONFIG_CHANGE_PERMISSION, InboxId, InboxKind, PermissionAnswer},
    status::{StatusEvent, Warning, WarningId},
};
use dovetail_api::agents::agent::AgentId;
use dovetail_tools::{SocketResponseBody, config::ProposeConfig};
use serde_json::json;

use crate::activity::inbox::Waiter;
use crate::config::{Config, ConfigError};
use crate::engine::{Core, Input};
use crate::mcp::tools::{error, ok};
use crate::settings::edit::{self, Applies};

/// The warning shown while `config.toml` does not parse.
const INVALID_WARNING: &str = "config-invalid";
/// How long the watcher waits for an editor's burst of writes to settle.
const SETTLE: Duration = Duration::from_millis(200);

/// The watcher of the config folder, and whether a re-read is already due.
#[derive(Default)]
pub(crate) struct ConfigWatch {
    watcher: Option<notify::RecommendedWatcher>,
    check_due: bool,
}

impl Core {
    fn config_file(&self) -> PathBuf {
        self.paths.config.join("config.toml")
    }

    /// The file's text; empty when there is none.
    fn config_text(&self) -> Result<String, ConfigError> {
        let path = self.config_file();
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(source) => Err(ConfigError::Io { path, source }),
        }
    }

    /// `config_propose`: raises the y/n item with the exact diff. Nothing is written until `y`.
    pub(crate) fn propose_config(
        &mut self,
        agent: &AgentId,
        proposal: ProposeConfig,
    ) -> SocketResponseBody {
        let text = match self.config_text() {
            Ok(text) => text,
            Err(e) => return error(e.to_string()),
        };
        let prepared = match edit::prepare(&text, &proposal.changes) {
            Ok(p) => p,
            Err(e) => return error(e.to_string()),
        };
        let changes: Vec<_> = prepared
            .changes
            .iter()
            .map(|c| {
                json!({"key": c.key, "before": c.before, "after": c.after, "applies": c.applies.label()})
            })
            .collect();
        let cautions: Vec<_> = prepared.cautions.iter().map(|c| c.label()).collect();
        let kind = InboxKind::Permission {
            tool: CONFIG_CHANGE_PERMISSION.into(),
            input: json!({
                "why": proposal.why.trim(),
                "diff": prepared.diff,
                "changes": changes,
                "cautions": cautions,
            }),
            reason: None,
            suggestions: Vec::new(),
        };
        self.raise(
            agent,
            kind,
            Waiter::ConfigChange {
                changes: proposal.changes,
            },
        );
        ok(
            "Proposed the change to config.toml; it waits for the user's answer, and you will \
            get a message saying what applied.",
        )
    }

    /// `y` or `d` on a config item.
    pub(crate) async fn answer_config_proposal(&mut self, id: InboxId, answer: PermissionAnswer) {
        let yes = !matches!(answer, PermissionAnswer::Deny { .. });
        let Some(entry) = self.resolve(id, Some(if yes { "allowed" } else { "denied" }.into()))
        else {
            return;
        };
        let agent = entry.item.agent;
        let Waiter::ConfigChange { changes } = entry.waiter else {
            return;
        };
        let text = if let PermissionAnswer::Deny { message } = answer {
            let because = message.map(|m| format!(": {m}")).unwrap_or_default();
            format!("config_propose: the user declined; config.toml is unchanged{because}")
        } else {
            self.write_config(&changes).await
        };
        self.tell_agent(&agent, text);
        self.refresh_status(&agent);
    }

    /// Writes approved changes over the file as it is now, then reloads it. The answer for the
    /// proposer.
    async fn write_config(&mut self, changes: &[dovetail_tools::config::ConfigChange]) -> String {
        const FAILED: &str = "config_propose: the user approved, but";
        // The file may have changed since the proposal: the changes go over what is there now.
        let prepared = match self.config_text() {
            Ok(text) => edit::prepare(&text, changes).map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        let prepared = match prepared {
            Ok(p) => p,
            Err(e) => return format!("{FAILED} the change could not be made: {e}"),
        };
        let config = match Config::parse(&prepared.text) {
            Ok(c) => c,
            Err(e) => return format!("{FAILED} the result does not parse: {e}"),
        };
        let file = self.config_file();
        if let Some(dir) = file.parent()
            && let Err(e) = std::fs::create_dir_all(dir)
        {
            return format!("{FAILED} {} could not be created: {e}", dir.display());
        }
        if let Err(e) = edit::write_atomic(&file, &prepared.text) {
            return format!("{FAILED} {} could not be written: {e}", file.display());
        }
        self.activity(
            ActivityKind::Permission,
            None,
            format!(
                "config.toml: {} changed by an approved proposal",
                prepared
                    .changes
                    .iter()
                    .map(|c| c.key.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
        let notes = self.apply_config(config).await;
        let mut text = "config_propose: the user approved; config.toml is written.".to_owned();
        for change in &prepared.changes {
            text.push_str(&format!(
                "\n- {}: {} → {} ({})",
                change.key,
                change.before,
                change.after,
                change.applies.label()
            ));
        }
        for note in notes {
            text.push_str(&format!("\n{note}"));
        }
        text
    }

    /// Makes `config` the running config: memory caps go to running sessions, freed slice places
    /// start queued slices, and the UI gets a fresh snapshot. Returns notes for whoever asked.
    pub(crate) async fn apply_config(&mut self, config: Config) -> Vec<String> {
        let old = std::mem::replace(&mut self.config, config);
        let mut notes = Vec::new();
        if old.memory != self.config.memory {
            notes.push(self.recap_running_sessions().await);
        }
        if self.config.max_slices > old.max_slices {
            self.start_queued().await;
        }
        self.send_snapshot(false).await;
        notes
    }

    /// Sets each running session's `MemoryMax` to its cap under the current config.
    async fn recap_running_sessions(&mut self) -> String {
        if !matches!(
            self.sessions.scopes,
            crate::memory::Scopes::Available { .. }
        ) {
            return "Memory caps are off in this Dovetail, so running sessions stay uncapped; \
                    new caps apply if caps come on."
                .into();
        }
        let program = self
            .options
            .systemctl
            .clone()
            .unwrap_or_else(|| "systemctl".into());
        let capped: Vec<AgentId> = self
            .sessions
            .live
            .iter()
            .filter(|(_, live)| live.cgroup.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        let mut set = 0;
        let mut failed = Vec::new();
        for id in &capped {
            let unit = crate::memory::unit_name(self.tracking.project.key(), &id.0);
            let bytes = crate::memory::cap_bytes(self.cap_gb(id));
            let args = set_property_args(&unit, bytes);
            match tokio::process::Command::new(&program)
                .args(&args)
                .stdin(std::process::Stdio::null())
                .output()
                .await
            {
                Ok(out) if out.status.success() => set += 1,
                Ok(out) => failed.push(format!(
                    "{} ({})",
                    self.name_of(id),
                    String::from_utf8_lossy(&out.stderr).trim()
                )),
                Err(e) => failed.push(format!("{} ({e})", self.name_of(id))),
            }
        }
        let mut note = format!("Memory caps set on {set} running session(s).");
        if !failed.is_empty() {
            note.push_str(&format!(
                " Not set on {}; they get it when they restart.",
                failed.join(", ")
            ));
            tracing::warn!("setting memory caps: {}", failed.join("; "));
        }
        note
    }

    /// Watches the config folder (editors replace the file, so the folder is watched, not the
    /// file). The folder is made if missing, so a config.toml written later is seen too.
    pub(crate) fn watch_config(&mut self) {
        use notify::Watcher;
        let dir = self.paths.config.clone();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!("creating {}: {e}", dir.display());
            return;
        }
        let inputs = self.inputs.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            if event.kind.is_access() {
                return;
            }
            if event
                .paths
                .iter()
                .any(|p| p.file_name().is_some_and(|n| n == "config.toml"))
            {
                let _ = inputs.send(Input::ConfigChanged);
            }
        });
        match watcher {
            Ok(mut w) => match w.watch(&dir, notify::RecursiveMode::NonRecursive) {
                Ok(()) => self.app.config_watch.watcher = Some(w),
                Err(e) => tracing::warn!("watching {}: {e}", dir.display()),
            },
            Err(e) => tracing::warn!("watching config.toml: {e}"),
        }
    }

    /// The watcher saw a change: read the file once the burst of writes settles.
    pub(crate) fn config_changed(&mut self) {
        if std::mem::replace(&mut self.app.config_watch.check_due, true) {
            return;
        }
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            tokio::time::sleep(SETTLE).await;
            let _ = inputs.send(Input::ConfigCheck);
        });
    }

    /// Re-reads `config.toml` after a change on disk. A file that does not parse leaves the
    /// running config as it is, with a warning; a valid one replaces it.
    pub(crate) async fn reload_config(&mut self) {
        self.app.config_watch.check_due = false;
        let parsed = self.config_text().and_then(|text| {
            Config::parse(&text).map_err(|source| ConfigError::Parse {
                path: self.config_file(),
                source,
            })
        });
        let config = match parsed {
            Ok(config) => config,
            Err(e) => {
                let text = format!(
                    "config.toml was not applied, the running settings are kept: {}",
                    e.to_string().lines().next().unwrap_or_default()
                );
                tracing::warn!("config.toml: {e}");
                self.set_warning(INVALID_WARNING, text);
                return;
            }
        };
        self.clear_warning(INVALID_WARNING);
        if config == self.config {
            return;
        }
        let changed = edit::changed_settings(&self.config, &config);
        let notes = self.apply_config(config).await;
        let mut parts: Vec<String> = [Applies::Live, Applies::NewSessions, Applies::Restart]
            .into_iter()
            .filter_map(|how| {
                let names: Vec<&str> = changed
                    .iter()
                    .filter(|(_, h)| *h == how)
                    .map(|(n, _)| *n)
                    .collect();
                (!names.is_empty()).then(|| format!("{} {}", names.join(", "), how.label()))
            })
            .collect();
        parts.extend(notes);
        self.activity(
            ActivityKind::Lifecycle,
            None,
            format!("config.toml reloaded: {}", parts.join("; ")),
        );
    }

    fn set_warning(&mut self, id: &str, text: String) {
        let warning = Warning {
            id: WarningId(id.into()),
            text,
        };
        match self.activity.warnings.iter_mut().find(|w| w.id.0 == id) {
            Some(w) if *w == warning => return,
            Some(w) => *w = warning.clone(),
            None => self.activity.warnings.push(warning.clone()),
        }
        self.emit(Event::Status(StatusEvent::WarningSet(warning)));
    }

    fn clear_warning(&mut self, id: &str) {
        let before = self.activity.warnings.len();
        self.activity.warnings.retain(|w| w.id.0 != id);
        if self.activity.warnings.len() != before {
            self.emit(Event::Status(StatusEvent::WarningCleared(WarningId(
                id.into(),
            ))));
        }
    }
}

/// `systemctl` arguments that set a running scope's `MemoryMax`, until it ends (`--runtime`:
/// nothing is written under `~/.config/systemd`).
pub(crate) fn set_property_args(unit: &str, bytes: u64) -> Vec<String> {
    vec![
        "--user".into(),
        "set-property".into(),
        "--runtime".into(),
        format!("{unit}.scope"),
        format!("MemoryMax={bytes}"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_property_targets_the_scope_for_this_run_only() {
        assert_eq!(
            set_property_args("dovetail-p-slice-a", 3 << 30),
            [
                "--user",
                "set-property",
                "--runtime",
                "dovetail-p-slice-a.scope",
                "MemoryMax=3221225472"
            ]
        );
    }
}
