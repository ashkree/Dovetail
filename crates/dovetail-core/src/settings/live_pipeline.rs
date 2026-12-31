//! The pipeline files while Dovetail runs (ADR 0040): read at the start and after every edit, and
//! changed by an agent only through a proposal the user approves (`config_propose`).
//!
//! The pipeline in use is the last one without a mistake. The last good text of each file is kept
//! in the data folder too, so that a mistake at the next start does not leave out a stage of the
//! user's.

use std::path::PathBuf;

use dovetail_api::activity::ActivityKind;
use dovetail_api::activity::inbox::{CONFIG_CHANGE_PERMISSION, InboxKind, PermissionAnswer};
use dovetail_api::activity::status::{PIPELINE_WARNING, Warning, WarningId};
use dovetail_api::agents::agent::AgentId;
use dovetail_tools::SocketResponseBody;
use dovetail_tools::config::{ConfigFile, ProposeConfig};
use serde_json::json;

use super::edit::{self, EditError, Prepared, line_diff, prepare_pipeline};
use super::pipeline::{Pipeline, PipelineError, Texts, text};
use crate::activity::inbox::Waiter;
use crate::engine::{Core, screens::To};
use crate::mcp::tools::{error, ok};

/// A proposal worked out over the files as they are now.
struct Proposed {
    file: PathBuf,
    /// The file's name, as the user knows it.
    name: String,
    /// The new file; `None` when only prompts change.
    prepared: Option<Prepared>,
    /// All that changes, prompts included.
    diff: String,
}

/// Why a proposal cannot be made, or written.
#[derive(Debug, thiserror::Error)]
enum ProposalError {
    #[error(transparent)]
    Read(#[from] PipelineError),
    #[error(transparent)]
    Edit(#[from] EditError),
    #[error("this folder is no project yet, so it has no pipeline file of its own")]
    NoProject,
    #[error("the result would have a mistake: {0}")]
    Mistake(PipelineError),
    #[error("nothing would change")]
    Same,
    #[error("{0} could not be written: {1}")]
    Write(String, std::io::Error),
}

impl Core {
    fn project_id(&self) -> Option<String> {
        self.tracking.project.registered().map(|p| p.id.clone())
    }

    fn read_pipeline(&self, texts: &Texts) -> Result<Pipeline, PipelineError> {
        let has = |file: &str| self.paths.stage_prompt(file).is_file();
        Pipeline::read(texts, self.project_id().as_deref(), &has)
    }

    /// Reads the files at the start, and again when the folder becomes a project.
    pub(crate) fn load_pipeline(&mut self) {
        let project = self.project_id();
        let texts = Texts::read(&self.paths, project.as_deref());
        let read = texts
            .as_ref()
            .map_err(warning)
            .and_then(|t| self.read_pipeline(t).map_err(|e| warning(&e)));
        match (read, texts) {
            (Ok(pipeline), Ok(texts)) => {
                self.clear_warning(PIPELINE_WARNING);
                self.pipeline = pipeline;
                self.keep_texts(&texts);
            }
            (Err(mistake), texts) => {
                self.set_warning(mistake);
                if let Some(pipeline) = self.last_good(texts.ok()) {
                    self.pipeline = pipeline;
                }
            }
            (Ok(_), Err(_)) => {}
        }
    }

    /// Reads them again: something in the config folder changed.
    pub(crate) async fn reload_pipeline(&mut self) {
        let before = self.pipeline.clone();
        self.load_pipeline();
        if before == self.pipeline {
            return;
        }
        let sizes = self.pipeline.sizes.iter();
        let sizes: Vec<String> = sizes
            .map(|s| {
                format!(
                    "{}: {}",
                    s.size,
                    s.names(s.try_first == Some(true)).join(", ")
                )
            })
            .collect();
        self.activity(
            ActivityKind::Lifecycle,
            None,
            format!("New work goes by the changed stages. {}", sizes.join(". ")),
        );
        self.send_snapshot(To::All).await;
    }

    /// What holds while the files as they are have a mistake: the file without one counts, and
    /// the last good text of the other. `None`: whatever is in use.
    fn last_good(&self, now: Option<Texts>) -> Option<Pipeline> {
        let project = self.project_id();
        let last = Texts::last_good(&self.paths, project.as_deref())
            .map_err(|e| tracing::warn!("the last good pipeline: {e}"))
            .ok()?;
        if let Some(now) = now {
            let mixed = [
                Texts {
                    project: last.project.clone(),
                    ..now.clone()
                },
                Texts {
                    every: last.every.clone(),
                    ..now
                },
            ];
            if let Some(good) = mixed.iter().find_map(|t| self.read_pipeline(t).ok()) {
                return Some(good);
            }
        }
        // A prompt file may be gone since: its stage stays, and says so when it is reached.
        Pipeline::read(&last, project.as_deref(), &|_| true).ok()
    }

    /// Keeps the files' texts for when they have a mistake.
    fn keep_texts(&self, texts: &Texts) {
        let project = self.project_id();
        let mut files = vec![(self.paths.last_pipeline(None), &texts.every)];
        if let Some(id) = &project {
            files.push((self.paths.last_pipeline(Some(id)), &texts.project));
        }
        for (path, now) in files {
            if text(&path).is_ok_and(|kept| kept == *now) {
                continue;
            }
            if let Err(e) = edit::write_atomic(&path, now) {
                tracing::warn!("keeping the pipeline in {}: {e}", path.display());
            }
        }
    }

    /// Works a proposal out and checks what comes of it.
    fn pipeline_change(&self, proposal: &ProposeConfig) -> Result<Proposed, ProposalError> {
        let project = self.project_id();
        let mut texts = Texts::read(&self.paths, project.as_deref())?;
        let (file, name, target) = if proposal.file == ConfigFile::ProjectPipeline {
            let id = project.as_deref().ok_or(ProposalError::NoProject)?;
            (
                self.paths.pipeline(Some(id)),
                format!("{id}.pipeline.toml"),
                &mut texts.project,
            )
        } else {
            (
                self.paths.pipeline(None),
                "pipeline.toml".to_owned(),
                &mut texts.every,
            )
        };
        let prepared = match prepare_pipeline(target, &proposal.changes) {
            Ok(prepared) => Some(prepared),
            Err(EditError::NoChange) if !proposal.prompts.is_empty() => None,
            Err(e) => return Err(e.into()),
        };
        let mut diff = String::new();
        if let Some(prepared) = &prepared {
            *target = prepared.text.clone();
            diff = format!("{name}\n{}", prepared.diff);
        }
        for prompt in &proposal.prompts {
            let path = self.paths.stage_prompt(&prompt.name);
            let before = text(&path)?;
            let lines = line_diff(&before, &prompt.text);
            if !lines.is_empty() {
                let gap = if diff.is_empty() { "" } else { "\n" };
                diff.push_str(&format!("{gap}stages/{}\n{lines}", prompt.name));
            }
        }
        if diff.is_empty() {
            return Err(ProposalError::Same);
        }
        let has = |file: &str| {
            proposal.prompts.iter().any(|p| p.name == file)
                || self.paths.stage_prompt(file).is_file()
        };
        Pipeline::read(&texts, project.as_deref(), &has).map_err(ProposalError::Mistake)?;
        Ok(Proposed {
            file,
            name,
            prepared,
            diff,
        })
    }

    /// `config_propose` for a pipeline file: raises the y/n item with all that changes.
    pub(crate) fn propose_pipeline(
        &mut self,
        agent: &AgentId,
        proposal: ProposeConfig,
    ) -> SocketResponseBody {
        match self.pipeline_change(&proposal) {
            Ok(proposed) => {
                let name = proposed.name.clone();
                self.raise_pipeline(agent, proposal, proposed);
                ok(format!(
                    "Proposed the change to {name}; it waits for the user's answer, which \
                     arrives as a message."
                ))
            }
            Err(e) => error(e.to_string()),
        }
    }

    fn raise_pipeline(&mut self, agent: &AgentId, proposal: ProposeConfig, proposed: Proposed) {
        let changes = proposed.prepared.iter().flat_map(|p| &p.changes);
        let changes: Vec<_> = changes
            .map(|c| {
                json!({"key": c.key, "before": c.before, "after": c.after, "applies": c.applies.label()})
            })
            .collect();
        let kind = InboxKind::Permission {
            tool: CONFIG_CHANGE_PERMISSION.into(),
            input: json!({
                "file": proposed.name,
                "why": proposal.why.trim(),
                "diff": proposed.diff,
                "changes": changes,
                "cautions": [],
                "held": false,
            }),
            reason: None,
            suggestions: Vec::new(),
        };
        let title = proposal.title.clone();
        let waiter = Waiter::PipelineChange {
            proposal,
            diff: proposed.diff,
        };
        self.raise_titled(agent, kind, waiter, title.as_deref());
    }

    /// The user's answer to a proposal. What the proposer is told.
    pub(crate) async fn answer_pipeline(
        &mut self,
        agent: &AgentId,
        proposal: ProposeConfig,
        diff: &str,
        answer: PermissionAnswer,
    ) -> String {
        if let PermissionAnswer::Deny { message } = answer {
            let because = message.map(|m| format!(": {m}")).unwrap_or_default();
            return format!("config_propose: the user declined; nothing is changed{because}");
        }
        let proposed = match self.pipeline_change(&proposal) {
            Ok(proposed) => proposed,
            Err(e) => {
                self.fail(format!("The stages are unchanged: {e}"));
                return format!("config_propose: the user approved, but {e}");
            }
        };
        if proposed.diff != diff {
            self.raise_pipeline(agent, proposal, proposed);
            return "config_propose: the files changed while your proposal waited, so what the \
                    user approved no longer fits. Nothing was written; the user was asked again."
                .into();
        }
        if let Err(e) = self.write_pipeline(&proposal, &proposed) {
            self.fail(format!("The stages are not all changed: {e}"));
            return format!("config_propose: the user approved, but {e}");
        }
        self.activity(
            ActivityKind::Permission,
            None,
            format!("{} changed by an approved proposal", proposed.name),
        );
        self.reload_pipeline().await;
        format!(
            "config_propose: the user approved, and {} is written. It applies to work planned or \
             started from now on; work under way keeps its stages. `areas_list` shows the sizes.",
            proposed.name
        )
    }

    /// The prompts first: the file may name one of them.
    fn write_pipeline(
        &self,
        proposal: &ProposeConfig,
        proposed: &Proposed,
    ) -> Result<(), ProposalError> {
        let mut files: Vec<(PathBuf, &str)> = proposal
            .prompts
            .iter()
            .map(|p| (self.paths.stage_prompt(&p.name), p.text.as_str()))
            .collect();
        if let Some(prepared) = &proposed.prepared {
            files.push((proposed.file.clone(), &prepared.text));
        }
        for (path, text) in files {
            let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
            folder
                .and_then(|()| edit::write_atomic(&path, text))
                .map_err(|e| ProposalError::Write(path.display().to_string(), e))?;
        }
        Ok(())
    }
}

fn warning(e: &PipelineError) -> Warning {
    Warning {
        id: WarningId(PIPELINE_WARNING.into()),
        text: format!(
            "The stages of your work have a mistake, so the last good ones stay in use. {e}"
        ),
    }
}
