//! XDG paths for Dovetail's state, config, logs and sockets. Nothing is written into user repos.

use std::path::PathBuf;

use dovetail_platform::dirs;
use dovetail_tools::env;

/// The user's home directory (`$HOME`), or empty if unset.
pub(crate) fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Base directories, resolved once from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// `$XDG_DATA_HOME/dovetail`: databases and per-project data.
    pub data: PathBuf,
    /// `$XDG_CONFIG_HOME/dovetail`: `config.toml`, `roles/`, `projects/<id>.toml`.
    pub config: PathBuf,
    /// `$XDG_STATE_HOME/dovetail`: logs and worktree setup state.
    pub state: PathBuf,
    /// `$XDG_RUNTIME_DIR/dovetail`, or `<state>/run` on macOS: sockets.
    pub runtime: PathBuf,
}

impl Paths {
    /// Resolve from `XDG_*` and `HOME`, by the rules of this system (`dovetail_platform::dirs`).
    /// Each `DOVETAIL_*_DIR` (`dovetail_tools::env`) replaces one whole directory, for dev
    /// builds in a slice.
    pub fn from_env() -> Self {
        let dir = |var: &str| {
            std::env::var_os(var)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let dirs = dirs::resolve(
            dirs::Os::CURRENT,
            dirs::Env {
                home: home_dir(),
                temp: std::env::temp_dir(),
                xdg: dirs::Given {
                    data: dir("XDG_DATA_HOME"),
                    config: dir("XDG_CONFIG_HOME"),
                    state: dir("XDG_STATE_HOME"),
                    runtime: dir("XDG_RUNTIME_DIR"),
                },
                overrides: dirs::Given {
                    data: dir(env::DATA_DIR),
                    config: dir(env::CONFIG_DIR),
                    state: dir(env::STATE_DIR),
                    runtime: dir(env::RUNTIME_DIR),
                },
            },
        );
        Self {
            data: dirs.data,
            config: dirs.config,
            state: dirs.state,
            runtime: dirs.runtime,
        }
    }

    /// The four directories as `DOVETAIL_*_DIR` variables, to pin a child process (the worktree
    /// hook, the MCP bridge) to this app's state whatever its session's environment says.
    pub fn pinned_env(&self) -> Vec<(&'static str, PathBuf)> {
        vec![
            (env::DATA_DIR, self.data.clone()),
            (env::CONFIG_DIR, self.config.clone()),
            (env::STATE_DIR, self.state.clone()),
            (env::RUNTIME_DIR, self.runtime.clone()),
        ]
    }

    /// The lock whose holder may run a heavy check (`code::heavy`), one for every project.
    pub fn heavy_lock(&self) -> PathBuf {
        self.runtime.join("heavy.lock")
    }

    /// `attachments/`: images pasted into a chat bar, kept so a sent message can name its files.
    pub fn attachments(&self) -> PathBuf {
        self.data.join("attachments")
    }

    /// `registry.db`, listing every registered project.
    pub fn registry_db(&self) -> PathBuf {
        self.data.join("registry.db")
    }

    /// `usage.db`: what every project and Home used of the account limits.
    pub fn usage_db(&self) -> PathBuf {
        self.data.join("usage.db")
    }

    /// Home's own state folder, `<data>/home/`, holding Home's persistent `state.db`.
    pub fn home_dir(&self) -> PathBuf {
        self.data.join("home")
    }

    /// Home's persistent `state.db`, `<data>/home/state.db` (hidden from the project list).
    pub fn home_state_db(&self) -> PathBuf {
        self.home_dir().join("state.db")
    }

    /// A project's own state folder, `<data>/projects/<id>/`: its `state.db`, ephemeral
    /// `handoff.md`, default research folder, worktrees and the coordinator's `home/`.
    pub fn project_dir(&self, project: &str) -> PathBuf {
        self.data.join("projects").join(project)
    }

    /// The coordinator's working folder, `<data>/projects/<id>/home/` (ADR 0021 point 3): empty,
    /// so a search from there does not walk `state.db` or the slice worktrees. Each repo is
    /// attached with `--add-dir`.
    pub fn project_home(&self, project: &str) -> PathBuf {
        self.project_dir(project).join("home")
    }

    /// A project's `state.db`.
    pub fn state_db(&self, project: &str) -> PathBuf {
        self.project_dir(project).join("state.db")
    }

    /// Default parent of new Claude profiles made by `dovetail login`: `<data>/profiles/` (ADR
    /// 0009).
    pub fn profiles(&self) -> PathBuf {
        self.data.join("profiles")
    }

    /// `upgrade/`: where `:upgrade` builds and stages the next binary (ADR 0014).
    pub fn upgrade(&self) -> PathBuf {
        self.data.join("upgrade")
    }

    /// A project's worktree recipe.
    pub fn recipe(&self, project: &str) -> PathBuf {
        self.config.join("projects").join(format!("{project}.toml"))
    }

    /// The pipeline file for every project, or for one (ADR 0040).
    pub fn pipeline(&self, project: Option<&str>) -> PathBuf {
        match project {
            Some(id) => self
                .config
                .join("projects")
                .join(format!("{id}.pipeline.toml")),
            None => self.config.join("pipeline.toml"),
        }
    }

    /// The last text of a pipeline file ([`Paths::pipeline`]) without a mistake.
    pub fn last_pipeline(&self, project: Option<&str>) -> PathBuf {
        let folder = project.map_or_else(|| self.data.clone(), |id| self.project_dir(id));
        folder.join("pipeline.last-good.toml")
    }

    /// Where the chats of a project's ideas start: a folder outside every repo, so that Claude
    /// Code finds no `CLAUDE.md` of one.
    pub fn ideate_dir(&self, project: &str) -> PathBuf {
        self.project_dir(project).join("ideate")
    }

    /// An installed role prompt, e.g. `coordinator` or `slice`.
    pub fn role_prompt(&self, role: &str) -> PathBuf {
        self.config.join("roles").join(format!("{role}.md"))
    }

    /// The folder of the stage prompts (ADR 0040).
    pub fn stages(&self) -> PathBuf {
        self.config.join("stages")
    }

    /// An installed stage prompt, e.g. `build.md`.
    pub fn stage_prompt(&self, file: &str) -> PathBuf {
        self.stages().join(file)
    }

    /// Shared skill library (`<config>/skills/`): each skill is `<name>/SKILL.md`.
    pub fn skills_dir(&self) -> PathBuf {
        self.config.join("skills")
    }

    /// One skill folder in the shared skill library (`<config>/skills/<name>`).
    pub fn skill(&self, name: &str) -> PathBuf {
        self.skills_dir().join(name)
    }

    /// The app's socket for a project (mode 0600).
    pub fn socket(&self, project: &str) -> PathBuf {
        self.runtime.join(format!("{project}.sock"))
    }

    /// Where slice worktrees were made before ADR 0034, outside every repo. New ones go in
    /// `<main checkout>/.worktrees/` (`code::worktree::worktree_path`); this folder holds only
    /// worktrees not migrated yet (`dovetail worktrees migrate`).
    pub fn worktrees(&self, project: &str) -> PathBuf {
        self.data.join("projects").join(project).join("worktrees")
    }

    /// Ephemeral coordinator handoff for `:handoff` and driver switches (ADR 0032 §4).
    pub fn handoff(&self, project: &str) -> PathBuf {
        self.data.join("projects").join(project).join("handoff.md")
    }

    /// Generated launch files for one session (`settings.json`, `mcp.json`), never in a repo.
    /// `project` is the project id, or the app's key for a folder not registered yet.
    pub fn run_dir(&self, project: &str, agent: &str) -> PathBuf {
        self.state.join("run").join(project).join(agent)
    }

    /// Setup state for every worktree of a project (or of a folder's key before registration).
    pub fn setup_root(&self, project: &str) -> PathBuf {
        self.state.join("setup").join(project)
    }

    /// Setup state for one worktree, so a repeat hook call returns at once (B5).
    pub fn setup_state(&self, project: &str, worktree: &str) -> PathBuf {
        self.setup_root(project).join(worktree)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_paths_live_under_data_home() {
        let paths = Paths {
            data: PathBuf::from("/data/dovetail"),
            config: PathBuf::from("/config/dovetail"),
            state: PathBuf::from("/state/dovetail"),
            runtime: PathBuf::from("/run/dovetail"),
        };
        assert_eq!(paths.home_dir(), PathBuf::from("/data/dovetail/home"));
        assert_eq!(
            paths.home_state_db(),
            PathBuf::from("/data/dovetail/home/state.db")
        );
    }
}
