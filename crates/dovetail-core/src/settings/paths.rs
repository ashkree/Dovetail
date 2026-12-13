//! XDG paths for Dovetail's state, config, logs and sockets. Nothing is written into user repos.

use std::path::PathBuf;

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
    /// `$XDG_RUNTIME_DIR/dovetail`: sockets.
    pub runtime: PathBuf,
}

impl Paths {
    /// Resolve from `XDG_*` and `HOME`, with the XDG defaults. Each `DOVETAIL_*_DIR`
    /// (`dovetail_tools::env`) replaces one whole directory, for dev builds in a slice.
    pub fn from_env() -> Self {
        let mut paths = Self::from_xdg();
        let over = |var: &str, dir: &mut PathBuf| {
            if let Some(v) = std::env::var_os(var).filter(|v| !v.is_empty()) {
                *dir = PathBuf::from(v);
            }
        };
        over(env::DATA_DIR, &mut paths.data);
        over(env::CONFIG_DIR, &mut paths.config);
        over(env::STATE_DIR, &mut paths.state);
        over(env::RUNTIME_DIR, &mut paths.runtime);
        paths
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

    fn from_xdg() -> Self {
        let home = home_dir();
        let xdg = |var: &str, fallback: &str| {
            std::env::var_os(var)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(fallback))
                .join("dovetail")
        };
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("dovetail");
        Self {
            data: xdg("XDG_DATA_HOME", ".local/share"),
            config: xdg("XDG_CONFIG_HOME", ".config"),
            state: xdg("XDG_STATE_HOME", ".local/state"),
            runtime,
        }
    }

    /// `attachments/`: images pasted into a chat bar, kept so a sent message can name its files.
    pub fn attachments(&self) -> PathBuf {
        self.data.join("attachments")
    }

    /// `registry.db`, listing every registered project.
    pub fn registry_db(&self) -> PathBuf {
        self.data.join("registry.db")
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

    /// An installed role prompt, e.g. `coordinator` or `slice`.
    pub fn role_prompt(&self, role: &str) -> PathBuf {
        self.config.join("roles").join(format!("{role}.md"))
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
