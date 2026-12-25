//! Where Dovetail keeps its data, config, state and sockets.
//!
//! macOS uses the same XDG-style folders as Linux, except for sockets: they live in `run/` inside
//! the state folder, because macOS has no `$XDG_RUNTIME_DIR` and its `$TMPDIR` is both cleaned
//! and too long for a socket path (104 bytes at most).
//!
//! [`resolve`] is a pure function of its inputs, so both systems are tested on either.

use std::path::{Path, PathBuf};

/// The folder name under each XDG base directory.
const APP: &str = "dovetail";

/// The system whose rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// Linux.
    Linux,
    /// macOS.
    MacOs,
}

impl Os {
    /// The system this build runs on.
    pub const CURRENT: Os = if cfg!(target_os = "macos") {
        Os::MacOs
    } else {
        Os::Linux
    };
}

/// One optional folder of each kind. An unset or empty variable is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Given {
    /// For databases and per-project data.
    pub data: Option<PathBuf>,
    /// For `config.toml`, role prompts and recipes.
    pub config: Option<PathBuf>,
    /// For logs, launch files and setup state.
    pub state: Option<PathBuf>,
    /// For sockets.
    pub runtime: Option<PathBuf>,
}

/// The environment values the folders depend on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env {
    /// `$HOME`, or empty if unset.
    pub home: PathBuf,
    /// The system's temporary folder; Linux keeps sockets there without `$XDG_RUNTIME_DIR`.
    pub temp: PathBuf,
    /// The XDG base directories (`$XDG_DATA_HOME` and so on); `dovetail` is added to each.
    pub xdg: Given,
    /// `DOVETAIL_*_DIR`: each replaces one whole folder and always wins.
    pub overrides: Given,
}

/// Dovetail's four folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// Databases and per-project data.
    pub data: PathBuf,
    /// `config.toml`, role prompts and recipes.
    pub config: PathBuf,
    /// Logs, launch files and setup state.
    pub state: PathBuf,
    /// Sockets.
    pub runtime: PathBuf,
}

/// The four folders on `os`, given the values in `env`.
pub fn resolve(os: Os, env: Env) -> Dirs {
    let Env {
        home,
        temp,
        xdg,
        overrides,
    } = env;
    let under = |base: Option<PathBuf>, fallback: &str| {
        base.unwrap_or_else(|| home.join(fallback)).join(APP)
    };
    let state = overrides
        .state
        .unwrap_or_else(|| under(xdg.state, ".local/state"));
    let runtime = overrides.runtime.unwrap_or_else(|| match os {
        Os::Linux => xdg.runtime.unwrap_or(temp).join(APP),
        Os::MacOs => sockets_in(&state),
    });
    Dirs {
        data: overrides
            .data
            .unwrap_or_else(|| under(xdg.data, ".local/share")),
        config: overrides
            .config
            .unwrap_or_else(|| under(xdg.config, ".config")),
        state,
        runtime,
    }
}

/// The socket folder on macOS. Launch files use `run/<project>/` beside the `<project>.sock` files.
fn sockets_in(state: &Path) -> PathBuf {
    state.join("run")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Env {
        Env {
            home: "/home/you".into(),
            temp: "/var/folders/x/T".into(),
            ..Env::default()
        }
    }

    fn given(root: &str) -> Given {
        let dir = |name: &str| Some(Path::new(root).join(name));
        Given {
            data: dir("data"),
            config: dir("config"),
            state: dir("state"),
            runtime: dir("runtime"),
        }
    }

    #[test]
    fn both_systems_share_the_xdg_defaults_but_not_the_socket_folder() {
        let linux = resolve(Os::Linux, env());
        assert_eq!(linux.data, Path::new("/home/you/.local/share/dovetail"));
        assert_eq!(linux.config, Path::new("/home/you/.config/dovetail"));
        assert_eq!(linux.state, Path::new("/home/you/.local/state/dovetail"));
        assert_eq!(linux.runtime, Path::new("/var/folders/x/T/dovetail"));

        let mac = resolve(Os::MacOs, env());
        assert_eq!(
            mac.runtime,
            Path::new("/home/you/.local/state/dovetail/run")
        );
        assert_eq!(
            Dirs {
                runtime: linux.runtime.clone(),
                ..mac
            },
            linux
        );
    }

    #[test]
    fn xdg_variables_move_the_folders() {
        let env = Env {
            xdg: given("/x"),
            ..env()
        };
        let linux = resolve(Os::Linux, env.clone());
        assert_eq!(linux.data, Path::new("/x/data/dovetail"));
        assert_eq!(linux.config, Path::new("/x/config/dovetail"));
        assert_eq!(linux.state, Path::new("/x/state/dovetail"));
        assert_eq!(linux.runtime, Path::new("/x/runtime/dovetail"));
        // macOS sockets follow the state folder, whatever $XDG_RUNTIME_DIR says.
        let mac = resolve(Os::MacOs, env);
        assert_eq!(mac.runtime, Path::new("/x/state/dovetail/run"));
    }

    #[test]
    fn overrides_win_as_whole_folders() {
        let env = Env {
            xdg: given("/x"),
            overrides: given("/dev"),
            ..env()
        };
        for os in [Os::Linux, Os::MacOs] {
            let dirs = resolve(os, env.clone());
            assert_eq!(dirs.data, Path::new("/dev/data"));
            assert_eq!(dirs.config, Path::new("/dev/config"));
            assert_eq!(dirs.state, Path::new("/dev/state"));
            assert_eq!(dirs.runtime, Path::new("/dev/runtime"));
        }
    }

    #[test]
    fn macos_sockets_follow_an_overridden_state_folder() {
        let mut env = env();
        env.overrides.state = Some("/dev/state".into());
        assert_eq!(resolve(Os::MacOs, env).runtime, Path::new("/dev/state/run"));
    }
}
