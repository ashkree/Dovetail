//! The `config` suite: `config_propose`, a change to Dovetail's `config.toml` the user approves
//! (task #59).

use serde::{Deserialize, Serialize};

use crate::catalog::Role;
use crate::error::{ToolError, text};

/// Tools in the `config` suite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigTool {
    /// `config_propose`: ask the user to change `config.toml`.
    Propose(ProposeConfig),
}

impl ConfigTool {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            ConfigTool::Propose(_) => "config_propose",
        }
    }

    pub(crate) fn validate(&self, _role: Role) -> Result<(), ToolError> {
        match self {
            ConfigTool::Propose(p) => {
                text("why", &p.why)?;
                if p.changes.is_empty() && p.prompts.is_empty() {
                    return Err(ToolError::Empty("changes"));
                }
                if p.file == ConfigFile::Config && !p.prompts.is_empty() {
                    return Err(ToolError::PromptsOfConfig);
                }
                for prompt in &p.prompts {
                    text("text", &prompt.text)?;
                    let name = prompt.name.strip_suffix(".md").unwrap_or_default();
                    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
                    if name.is_empty() || !name.bytes().all(plain) {
                        return Err(ToolError::PromptName(prompt.name.clone()));
                    }
                }
                for change in &p.changes {
                    text("key", &change.key)?;
                }
                Ok(())
            }
        }
    }
}

/// `config_propose`: changes to `~/.config/dovetail/config.toml` or a pipeline file. They wait in Needs you; the
/// file is written, keeping the user's comments, only on the user's yes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposeConfig {
    /// The file they are for.
    #[serde(default)]
    pub file: ConfigFile,
    /// The changes, applied in order.
    #[serde(default)]
    pub changes: Vec<ConfigChange>,
    /// Stage prompts to write with a pipeline file, new or changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompts: Vec<PromptFile>,
    /// Why, in a line, for the user.
    pub why: String,
    /// A short gist of what the user is asked, about 60 characters, shown in the side panel's
    /// Needs you list (task #69). Left out, the panel uses the first sentence instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// A file `config_propose` can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigFile {
    /// `config.toml`.
    #[default]
    Config,
    /// `pipeline.toml`: the sizes and stages of work in every project (ADR 0040).
    Pipeline,
    /// The same for this project only.
    ProjectPipeline,
}

/// A stage's prompt, whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptFile {
    /// Its file name in `~/.config/dovetail/stages/`, such as `security.md`.
    pub name: String,
    /// The whole text.
    pub text: String,
}

/// One change: a dotted key and its new value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigChange {
    /// The dotted key, such as `max_areas_on`, `memory.slice_gb` or `mcp.context7`.
    pub key: String,
    /// The new value as JSON (an object becomes a table); `null` removes the key.
    #[serde(default)]
    pub value: serde_json::Value,
}
