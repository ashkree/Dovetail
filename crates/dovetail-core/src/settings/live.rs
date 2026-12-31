//! `config.toml` changed while Dovetail runs (task #59): an agent's `config_propose` the user
//! approved, or an edit of the file itself, seen by a file watcher. Safe settings replace the
//! running ones at once; memory caps reach running sessions through `systemctl set-property`
//! (on macOS, with the next memory sample);
//! what only a restart can change is said so. The file is also writable by agents, so an edit
//! that changes a sensitive setting ([`SENSITIVE_SETTINGS`]: what runs, who is billed, what
//! sessions may do) is held: the running config keeps the old values and a Needs-you item asks
//! the user. A file that does not parse never replaces the running config: a warning says why
//! until it is fixed.

use std::path::PathBuf;
use std::time::Duration;

use dovetail_api::Event;
use dovetail_api::activity::{
    ActivityKind,
    inbox::{CONFIG_CHANGE_PERMISSION, InboxId, InboxKind, PermissionAnswer},
    status::{Warning, WarningId},
};
use dovetail_api::agents::agent::AgentId;
use dovetail_api::app::{AppEvent, Setting, Settings};
use dovetail_tools::{
    Role, SocketResponseBody, Suite,
    config::{ConfigFile, ProposeConfig},
};
use serde_json::json;

use crate::activity::inbox::Waiter;
use crate::config::{Config, ConfigError};
use crate::engine::screens::To;
use crate::engine::{COORDINATOR, Core, Input};
use crate::mcp::tools::{error, ok};
use crate::settings::edit::{self, Applies, Caution, EditError, Prepared};

/// The warning shown while `config.toml` does not parse.
const INVALID_WARNING: &str = "config-invalid";
/// How long the watcher waits for an editor's burst of writes to settle.
const SETTLE: Duration = Duration::from_millis(200);

/// How long one `systemctl set-property` may take before it is given up on.
const SYSTEMCTL_TIMEOUT: Duration = Duration::from_secs(5);

/// The watcher of the config folder, and what it knows of the file.
#[derive(Default)]
pub(crate) struct ConfigWatch {
    watcher: Option<notify::RecommendedWatcher>,
    check_due: bool,
    /// A text of the file whose sensitive settings are the running ones: what the user is shown
    /// as "before" when a hand edit changes them.
    baseline: String,
    /// The sensitive hand edit waiting for the user's answer.
    held: Option<HeldEdit>,
    /// The sensitive hand edit the user declined: not asked about again until it changes.
    declined: Option<Config>,
    /// Roles already told their `[suites]` list has no `config`.
    suites_noticed: Vec<&'static str>,
}

/// A hand edit of sensitive settings, waiting in Needs you.
struct HeldEdit {
    item: InboxId,
    /// The file's config when the item was raised.
    target: Config,
}

/// Why a change was not written to `config.toml`.
#[derive(Debug, thiserror::Error)]
enum WriteError {
    /// The file cannot be read.
    #[error(transparent)]
    Read(#[from] ConfigError),
    /// The change does not fit it.
    #[error("the change could not be made: {0}")]
    Edit(#[from] EditError),
    /// What comes out is no config.
    #[error("the result does not parse: {0}")]
    Invalid(#[from] toml::de::Error),
    /// Somebody else's edit waits for the user.
    #[error(
        "config.toml has edits to sensitive settings that are not applied (waiting in Needs you, \
         or declined). Nothing was written; answer or revert those first, then try again."
    )]
    Held,
    /// There is no folder for it.
    #[error("{0} could not be created: {1}")]
    Folder(String, std::io::Error),
    /// The file cannot be written.
    #[error("{0} could not be written: {1}")]
    File(String, std::io::Error),
}

/// The warning for a `config.toml` that cannot be used; the running settings are kept.
pub(crate) fn invalid_config_warning(e: &ConfigError) -> Warning {
    Warning {
        id: WarningId(INVALID_WARNING.into()),
        text: format!(
            "config.toml was not applied, the running settings are kept: {}",
            e.to_string().lines().next().unwrap_or_default()
        ),
    }
}

/// Whether an event in the config folder may have changed `config.toml`, a pipeline file or a
/// stage's prompt. Everything but reads
/// counts, which holds for inotify and for macOS's FSEvents alike: the file is read once per
/// burst, after [`SETTLE`]. FSEvents reports resolved paths, so only the file name is compared.
fn config_touched(event: &notify::Event) -> bool {
    !event.kind.is_access()
        && event.paths.iter().any(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name == "config.toml" || name.ends_with("pipeline.toml") || name.ends_with(".md")
        })
}

/// Why a memory cap could not be set.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SystemctlError {
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Run(std::io::Error),
    #[error("systemctl took longer than {0:?}")]
    Slow(std::time::Duration),
}

/// Runs `systemctl` with `args`. `Err` says why it did not work.
async fn systemctl(
    program: &std::ffi::OsStr,
    args: &[String],
    timeout: std::time::Duration,
) -> Result<(), SystemctlError> {
    let run = tokio::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(timeout, run).await {
        Ok(Ok(out)) if out.status.success() => Ok(()),
        Ok(Ok(out)) => Err(SystemctlError::Refused(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        )),
        Ok(Err(e)) => Err(SystemctlError::Run(e)),
        Err(_) => Err(SystemctlError::Slow(timeout)),
    }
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
        if proposal.file != ConfigFile::Config {
            return self.propose_pipeline(agent, proposal);
        }
        let text = match self.config_text() {
            Ok(text) => text,
            Err(e) => return error(e.to_string()),
        };
        let prepared = match edit::prepare(&text, &proposal.changes) {
            Ok(p) => p,
            Err(e) => return error(e.to_string()),
        };
        self.raise_proposal(
            agent,
            proposal.changes,
            proposal.why,
            &prepared,
            proposal.title.as_deref(),
        );
        ok(
            "Proposed the change to config.toml; it waits for the user's answer, and you will \
            get a message saying what applied.",
        )
    }

    /// Puts a proposal in Needs you, showing `prepared`.
    fn raise_proposal(
        &mut self,
        agent: &AgentId,
        changes: Vec<dovetail_tools::config::ConfigChange>,
        why: String,
        prepared: &Prepared,
        title: Option<&str>,
    ) {
        let kind = config_item(
            why.trim(),
            &prepared.diff,
            &prepared.changes,
            &prepared.cautions,
            false,
        );
        self.raise_titled(
            agent,
            kind,
            Waiter::ConfigChange {
                changes,
                why,
                diff: prepared.diff.clone(),
                cautions: prepared.cautions.clone(),
            },
            title,
        );
    }

    /// `y` or `d` on a config item.
    pub(crate) async fn answer_config_proposal(&mut self, id: InboxId, answer: PermissionAnswer) {
        let yes = !matches!(answer, PermissionAnswer::Deny { .. });
        let Some(entry) = self.resolve(id, Some(if yes { "allowed" } else { "denied" }.into()))
        else {
            return;
        };
        let agent = entry.item.agent;
        let title = entry.item.title;
        match entry.waiter {
            Waiter::ConfigHeld => self.answer_held_edit(id, yes).await,
            Waiter::PipelineChange { proposal, diff } => {
                let text = self.answer_pipeline(&agent, proposal, &diff, answer).await;
                self.tell_agent(&agent, text);
            }
            Waiter::ConfigChange {
                changes,
                why,
                diff,
                cautions,
            } => {
                let text = if let PermissionAnswer::Deny { message } = answer {
                    let because = message.map(|m| format!(": {m}")).unwrap_or_default();
                    format!("config_propose: the user declined; config.toml is unchanged{because}")
                } else {
                    self.write_config(&agent, changes, why, &diff, &cautions, title.as_deref())
                        .await
                };
                self.tell_agent(&agent, text);
            }
            _ => {}
        }
        self.refresh_status(&agent);
    }

    /// An approved change that could not be made: tells the user, and gives the proposer's answer.
    fn config_not_written(&mut self, why: &str) -> String {
        self.fail(format!("config.toml is unchanged: {why}"));
        format!("config_propose: the user approved, but {why}")
    }

    /// Sensitive settings the file has beyond the running ones wait for their own answer: writing
    /// on top of them would apply them too.
    fn may_write(&self, text: &str) -> Result<(), WriteError> {
        match Config::parse(text) {
            Ok(file) if file.sensitive_differs(&self.config) => Err(WriteError::Held),
            _ => Ok(()),
        }
    }

    /// Writes `prepared` and applies it. Returns what else to say about how it took effect.
    async fn put_config(
        &mut self,
        prepared: &Prepared,
        how: &str,
    ) -> Result<Vec<String>, WriteError> {
        let config = Config::parse(&prepared.text)?;
        let file = self.config_file();
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| WriteError::Folder(dir.display().to_string(), e))?;
        }
        edit::write_atomic(&file, &prepared.text)
            .map_err(|e| WriteError::File(file.display().to_string(), e))?;
        let keys: Vec<&str> = prepared.changes.iter().map(|c| c.key.as_str()).collect();
        self.activity(
            ActivityKind::Permission,
            None,
            format!("config.toml: {} changed {how}", keys.join(", ")),
        );
        self.app.config_watch.baseline = prepared.text.clone();
        self.app.config_watch.held = None;
        self.app.config_watch.declined = None;
        Ok(self.apply_config(config).await)
    }

    /// The settings the app can change, for whoever asked.
    pub(crate) fn send_settings(&mut self) {
        let config = &self.config;
        let settings = Settings {
            file: self.config_file().display().to_string(),
            default_model: config.default_model.clone(),
            side_chat_model: config.side_chat_model.clone(),
            home_model: config.home.model.clone(),
            max_slices: config.max_slices,
            max_efforts: config.max_efforts,
            coordinator_gb: config.memory.coordinator_gb,
            slice_gb: config.memory.slice_gb,
            accounts: config.profiles.keys().cloned().collect(),
        };
        self.emit(Event::App(AppEvent::SettingsLoaded(settings)));
    }

    /// The user's own change of a setting: written and applied at once.
    pub(crate) async fn change_setting(&mut self, setting: Setting) {
        match self.write_setting(setting).await {
            Ok(()) => self.send_settings(),
            Err(e) => self.fail(format!("The setting is unchanged: {e}")),
        }
    }

    async fn write_setting(&mut self, setting: Setting) -> Result<(), WriteError> {
        let (key, value) = match setting {
            Setting::DefaultModel(model) => ("default_model", json!(model)),
            Setting::SideChatModel(model) => ("side_chat_model", json!(model)),
            Setting::HomeModel(model) => ("home.model", json!(model)),
            Setting::MaxSlices(n) => ("max_slices", json!(n.max(1))),
            Setting::MaxEfforts(n) => ("max_efforts", json!(n.max(1))),
            Setting::CoordinatorGb(n) => ("memory.coordinator_gb", json!(n.max(1))),
            Setting::SliceGb(n) => ("memory.slice_gb", json!(n.max(1))),
        };
        let text = self.config_text()?;
        self.may_write(&text)?;
        let change = dovetail_tools::config::ConfigChange {
            key: key.into(),
            value,
        };
        let prepared = match edit::prepare(&text, &[change]) {
            Ok(prepared) => prepared,
            // It is so already.
            Err(EditError::NoChange | EditError::NotSet(_)) => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        self.put_config(&prepared, "by you").await?;
        Ok(())
    }

    /// Writes approved changes over the file as it is now, then reloads it. The answer for the
    /// proposer. The user approved `diff` and `cautions`: if the file changed so that they no
    /// longer hold, nothing is written and the user is asked again, under the same `title`.
    async fn write_config(
        &mut self,
        agent: &AgentId,
        changes: Vec<dovetail_tools::config::ConfigChange>,
        why: String,
        diff: &str,
        cautions: &[Caution],
        title: Option<&str>,
    ) -> String {
        let text = match self.config_text() {
            Ok(text) => text,
            Err(e) => return self.config_not_written(&e.to_string()),
        };
        // The file may have changed since the proposal: the changes go over what is there now.
        let prepared = match edit::prepare(&text, &changes) {
            Ok(p) => p,
            Err(EditError::NoChange) => {
                let waiting =
                    Config::parse(&text).is_ok_and(|file| file.sensitive_differs(&self.config));
                return if waiting {
                    "config_propose: config.toml already has these values (nothing to write); \
                     the sensitive ones apply once the user answers the config.toml item in \
                     Needs you"
                        .into()
                } else {
                    "config_propose: config.toml already has these values, so they are already \
                     applied; nothing was written"
                        .into()
                };
            }
            Err(e) => {
                return self.config_not_written(&format!("the change could not be made: {e}"));
            }
        };
        if let Err(e) = self.may_write(&text) {
            return self.config_not_written(&e.to_string());
        }
        if prepared.diff != diff || prepared.cautions != cautions {
            // Asked again with the new diff, under the title the proposer gave.
            self.raise_proposal(agent, changes, why, &prepared, title);
            return "config_propose: config.toml changed while your proposal waited, so the diff \
                    the user approved no longer matches. Nothing was written; the user was asked \
                    again with the new diff."
                .into();
        }
        let notes = match self.put_config(&prepared, "by an approved proposal").await {
            Ok(notes) => notes,
            Err(e) => return self.config_not_written(&e.to_string()),
        };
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
        if self.config.max_slices > old.max_slices || self.config.limits() != old.limits() {
            self.start_queued().await;
            self.start_next_job().await;
        }
        self.notice_suites_without_config();
        self.send_snapshot(To::All).await;
        notes
    }

    /// Once per role: a `[suites]` list that leaves out `config` where the default has it, so
    /// that role cannot call `config_propose`.
    pub(crate) fn notice_suites_without_config(&mut self) {
        let lists = [
            (
                "coordinator",
                Role::Coordinator,
                &self.config.suites.coordinator,
            ),
            (
                "effort_lead",
                Role::EffortLead,
                &self.config.suites.effort_lead,
            ),
        ];
        let missing: Vec<&'static str> = lists
            .into_iter()
            .filter(|(name, role, list)| {
                role.default_suites().contains(&Suite::Config)
                    && !list.contains(&Suite::Config)
                    && !self.app.config_watch.suites_noticed.contains(name)
            })
            .map(|(name, ..)| name)
            .collect();
        for name in missing {
            self.app.config_watch.suites_noticed.push(name);
            self.activity(
                ActivityKind::Lifecycle,
                None,
                format!(
                    "[suites] {name} has no \"config\": that role cannot propose changes to \
                     config.toml. Add \"config\" to the list to allow it."
                ),
            );
        }
    }

    /// Sets each running session's `MemoryMax` to its cap under the current config. Each call
    /// gets [`SYSTEMCTL_TIMEOUT`], and they run together, so a hung `systemctl` cannot stall
    /// the core for long.
    async fn recap_running_sessions(&mut self) -> String {
        if self.sessions.scopes == crate::memory::Scopes::Sampled {
            return format!(
                "Running sessions are held to the new memory caps from the next memory reading, \
                 within {} s.",
                crate::memory::SAMPLE_INTERVAL.as_secs()
            );
        }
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
        let timeout = self.options.systemctl_timeout.unwrap_or(SYSTEMCTL_TIMEOUT);
        let capped: Vec<AgentId> = self
            .sessions
            .live
            .iter()
            .filter(|(_, live)| live.cgroup.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        let mut calls = tokio::task::JoinSet::new();
        for id in &capped {
            let unit = crate::memory::unit_name(self.tracking.project.key(), &id.0);
            let args = set_property_args(&unit, crate::memory::cap_bytes(self.cap_gb(id)));
            let (program, name) = (program.clone(), self.name_of(id));
            calls.spawn(async move { (name, systemctl(&program, &args, timeout).await) });
        }
        let mut set = 0;
        let mut failed = Vec::new();
        while let Some(done) = calls.join_next().await {
            match done {
                Ok((_, Ok(()))) => set += 1,
                Ok((name, Err(why))) => failed.push(format!("{name} ({why})")),
                Err(e) => failed.push(format!("a session ({e})")),
            }
        }
        failed.sort();
        let mut note = format!("Memory caps set on {set} running session(s).");
        if let Err(why) = self.cap_everything().await {
            note.push_str(&format!(
                " The limit for everything together is not set: {why}"
            ));
        }
        if !failed.is_empty() {
            note.push_str(&format!(
                " Not set on {}; they get it when they restart.",
                failed.join(", ")
            ));
            tracing::warn!("setting memory caps: {}", failed.join("; "));
        }
        note
    }

    /// Holds all sessions together to `[memory] total_gb`, where they run in scopes.
    pub(crate) async fn cap_everything(&self) -> Result<(), SystemctlError> {
        if !matches!(
            self.sessions.scopes,
            crate::memory::Scopes::Available { .. }
        ) {
            return Ok(());
        }
        let program = self.options.systemctl.clone();
        let program = program.unwrap_or_else(|| "systemctl".into());
        let timeout = self.options.systemctl_timeout.unwrap_or(SYSTEMCTL_TIMEOUT);
        let bytes = crate::memory::cap_bytes(self.config.limits().total_gb);
        systemctl(&program, &crate::memory::cap_slice_args(bytes), timeout).await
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
        // The text the running config came from, when the file still says the same.
        self.app.config_watch.baseline = match self.config_text() {
            Ok(text) if Config::parse(&text).is_ok_and(|c| c == self.config) => text,
            _ => String::new(),
        };
        self.notice_suites_without_config();
        let inputs = self.inputs.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            if config_touched(&event) {
                let _ = inputs.send(Input::ConfigChanged);
            }
        });
        match watcher {
            Ok(mut w) => {
                // The projects' own files, and the prompts the stages need.
                for dir in [dir.clone(), dir.join("projects"), self.paths.stages()] {
                    let watched = std::fs::create_dir_all(&dir)
                        .map_err(notify::Error::from)
                        .and_then(|()| w.watch(&dir, notify::RecursiveMode::NonRecursive));
                    if let Err(e) = watched {
                        tracing::warn!("watching {}: {e}", dir.display());
                    }
                }
                self.app.config_watch.watcher = Some(w);
            }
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
    /// running config as it is, with a warning. A valid one replaces it, except for sensitive
    /// settings that changed: those keep their running values until the user approves them.
    pub(crate) async fn reload_config(&mut self) {
        self.app.config_watch.check_due = false;
        self.reload_config_with(None).await;
        self.reload_pipeline().await;
    }

    /// [`Core::reload_config`]; `approved` is a file config whose sensitive settings the user
    /// just said yes to.
    async fn reload_config_with(&mut self, approved: Option<&Config>) {
        let read = self.config_text().and_then(|text| {
            Config::parse(&text)
                .map(|config| (text, config))
                .map_err(|source| ConfigError::Parse {
                    path: self.config_file(),
                    source,
                })
        });
        let (text, file) = match read {
            Ok(read) => read,
            Err(e) => {
                tracing::warn!("config.toml: {e}");
                self.set_warning(invalid_config_warning(&e));
                return;
            }
        };
        self.clear_warning(INVALID_WARNING);
        let sensitive = file.sensitive_differs(&self.config)
            && approved.is_none_or(|a| a.sensitive_differs(&file));
        if !sensitive {
            // Nothing is held back: the file is the running config.
            self.forget_held_edit();
            self.app.config_watch.baseline = text;
            if file != self.config {
                self.reloaded(file).await;
            }
            return;
        }
        let declined = self
            .app
            .config_watch
            .declined
            .as_ref()
            .is_some_and(|d| !d.sensitive_differs(&file));
        let waiting = self
            .app
            .config_watch
            .held
            .as_ref()
            .is_some_and(|h| !h.target.sensitive_differs(&file));
        if !declined && !waiting {
            self.hold_edit(&text, &file);
        }
        // The rest of the file applies; the sensitive settings keep their running values.
        let safe = file.with_sensitive_from(&self.config);
        if safe != self.config {
            self.reloaded(safe).await;
        }
    }

    /// Takes `config` as the running config after a hand edit, and says what changed.
    async fn reloaded(&mut self, config: Config) {
        let changed = edit::changed_settings(&self.config, &config);
        let notes = self.apply_config(config).await;
        let mut parts: Vec<String> = [
            Applies::Live,
            Applies::NewSessions,
            Applies::NewProjects,
            Applies::NewWork,
            Applies::Restart,
        ]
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

    /// Drops the pending hand-edit item (and a declined one): the file no longer has sensitive
    /// edits to ask about.
    fn forget_held_edit(&mut self) {
        self.app.config_watch.declined = None;
        if let Some(held) = self.app.config_watch.held.take() {
            self.resolve(held.item, Some("withdrawn".into()));
        }
    }

    /// Asks the user about the file's sensitive settings.
    fn hold_edit(&mut self, text: &str, file: &Config) {
        let held = edit::held_changes(&self.app.config_watch.baseline, text);
        if held.changes.is_empty() {
            tracing::warn!("config.toml: sensitive settings differ but no line shows how");
            return;
        }
        if let Some(old) = self.app.config_watch.held.take() {
            self.resolve(old.item, Some("replaced".into()));
        }
        self.app.config_watch.declined = None;
        let names: Vec<&str> = held.changes.iter().map(|c| c.key.as_str()).collect();
        self.activity(
            ActivityKind::Permission,
            None,
            format!(
                "config.toml changed: {} held until you approve (see Needs you)",
                names.join(", ")
            ),
        );
        let kind = config_item(
            "config.toml changed: apply these sensitive changes?",
            &held.diff,
            &held.changes,
            &held.cautions,
            true,
        );
        let item = self.raise(&AgentId(COORDINATOR.into()), kind, Waiter::ConfigHeld);
        self.app.config_watch.held = Some(HeldEdit {
            item,
            target: file.clone(),
        });
    }

    /// The hand-edit item was dismissed: the same as `d`.
    pub(crate) fn config_held_dismissed(&mut self, id: InboxId) {
        if let Some(held) = self.app.config_watch.held.take_if(|h| h.item == id) {
            self.app.config_watch.declined = Some(held.target);
        }
    }

    /// `y` or `d` on the hand-edit item.
    async fn answer_held_edit(&mut self, id: InboxId, yes: bool) {
        let Some(held) = self.app.config_watch.held.take_if(|h| h.item == id) else {
            return;
        };
        if yes {
            self.activity(
                ActivityKind::Permission,
                None,
                "config.toml: the held sensitive changes were approved".into(),
            );
            // The file may have changed again since the item was raised: only what the user saw
            // is approved, anything else is asked about afresh.
            self.reload_config_with(Some(&held.target)).await;
        } else {
            self.app.config_watch.declined = Some(held.target);
            self.activity(
                ActivityKind::Permission,
                None,
                "config.toml: the held sensitive changes were not applied; they take effect at \
                 the next restart"
                    .into(),
            );
        }
    }
}

/// The Needs-you item for a config change: `why`, the changed lines, each change, the warnings.
/// `held`: it is a hand edit of the file, not an agent's proposal.
fn config_item(
    why: &str,
    diff: &str,
    changes: &[edit::ChangeSummary],
    cautions: &[Caution],
    held: bool,
) -> InboxKind {
    let changes: Vec<_> = changes
        .iter()
        .map(|c| json!({"key": c.key, "before": c.before, "after": c.after, "applies": c.applies.label()}))
        .collect();
    let cautions: Vec<_> = cautions.iter().map(|c| c.label()).collect();
    InboxKind::Permission {
        tool: CONFIG_CHANGE_PERMISSION.into(),
        input: json!({
            "why": why,
            "diff": diff,
            "changes": changes,
            "cautions": cautions,
            "held": held,
        }),
        reason: None,
        suggestions: Vec::new(),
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
    use notify::event::{AccessKind, AccessMode, CreateKind, DataChange, ModifyKind, RenameMode};
    use notify::{Event as FileEvent, EventKind};

    #[test]
    fn a_change_of_config_toml_is_noticed_on_linux_and_macos() {
        let at = |kind, path: &str| config_touched(&FileEvent::new(kind).add_path(path.into()));
        let file = "/home/u/.config/dovetail/config.toml";
        // inotify: written in place, or replaced by an editor's rename.
        let written = EventKind::Modify(ModifyKind::Data(DataChange::Any));
        assert!(at(written, file));
        let replaced = EventKind::Modify(ModifyKind::Name(RenameMode::To));
        assert!(at(replaced, file));
        // FSEvents: its own kinds, on the resolved path.
        let resolved = "/private/var/folders/x/dovetail/config.toml";
        for kind in [
            EventKind::Create(CreateKind::File),
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
        ] {
            assert!(at(kind, resolved), "{kind:?}");
        }
        // Reading it, or a change of another file, is nothing.
        let read = EventKind::Access(AccessKind::Close(AccessMode::Read));
        assert!(!at(read, file));
        assert!(!at(written, "/home/u/.config/dovetail/config.toml.swp"));
        // The pipeline files, and a prompt one of them may wait for.
        assert!(at(written, "/home/u/.config/dovetail/pipeline.toml"));
        assert!(at(
            written,
            "/home/u/.config/dovetail/projects/shop.pipeline.toml"
        ));
        assert!(at(written, "/home/u/.config/dovetail/stages/security.md"));
        assert!(!at(written, "/home/u/.config/dovetail/projects/shop.toml"));
    }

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
