//! Upgrading Dovetail from inside the app (ADR 0014): build the next binary in the background
//! into a staging folder, then swap it over the installed one while nothing runs it.
//!
//! This module is the blocking backbone, shared by the app (`:upgrade`, see [`flow`]) and the
//! `dovetail upgrade` command:
//!
//! - [`build`] fetches `origin/main` into a throwaway worktree (or builds the checkout itself
//!   with [`Source::Local`]), runs `cargo build --release`, and leaves the binary in
//!   `<data>/upgrade/staged/` with a [`Ready`] note. It never touches `~/.local/bin`.
//!   With an installed window ([`window_installed`]) it builds `dovetail-gui` too, or nothing.
//! - [`install_staged`] renames the staged binary (and the window, both or neither) over the installed one, and only when
//!   [`running_blockers`] finds no app and no helper of it (plan R5; the same rule as
//!   `scripts/install.sh`).
//!
//! Every process goes through the [`Exec`] trait, so tests run the steps with a fake.

pub(crate) mod flow;

use std::fs;
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use dovetail_platform::proc::{self, ProcError};
use serde::{Deserialize, Serialize};

use crate::paths::Paths;

/// The branch `:upgrade` builds, on `origin`.
pub const SOURCE_BRANCH: &str = "main";
/// The window's program and its package.
const WINDOW: &str = "dovetail-gui";
/// The folder of the window's page in a checkout, built by npm.
const PAGE: &str = "crates/dovetail-gui/ui";
/// How many lines of a failed build's output the Error item shows.
pub const BUILD_TAIL_LINES: usize = 20;
/// How long a quit waits for the app's own helpers to exit before it calls the install blocked.
pub const HELPER_EXIT_WAIT: Duration = Duration::from_secs(2);
/// How often a running step checks whether it was cancelled.
const POLL: Duration = Duration::from_millis(100);

/// The installed binary: `~/.local/bin/dovetail`, where `scripts/install.sh` puts it.
pub fn install_path() -> Result<PathBuf, UpgradeError> {
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .ok_or(UpgradeError::NoHome)?;
    Ok(PathBuf::from(home).join(".local/bin/dovetail"))
}

/// Where the window's program is installed: beside `dovetail`, as `scripts/install.sh` puts it.
pub fn window_path(install: &Path) -> PathBuf {
    install.with_file_name(WINDOW)
}

/// Whether the window is installed beside `install`. An upgrade then replaces both programs, so
/// that they never differ: a window refuses to work with another build's core.
pub fn window_installed(install: &Path) -> bool {
    window_path(install).is_file()
}

/// Whether `exe` is the installed binary. A dev build in a slice is not, and must not replace
/// the one the user works in.
pub fn is_installed_binary(exe: &Path, install: &Path) -> bool {
    match (exe.canonicalize(), install.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// What to build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `origin/main`, fetched into a throwaway worktree.
    OriginMain,
    /// The checkout itself (`--local`), half-finished edits and all.
    Local,
}

/// A build that finished and waits to be installed, written next to the staged binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ready {
    /// Where it came from: a short commit id, or `<id> (local checkout)`.
    pub source: String,
    /// Role prompts, skill files and the recipe whose installed copy differs from the new build's,
    /// as `roles/slice.md`. Upgrade never overwrites them; `scripts/bootstrap.sh` updates the ones
    /// the user never edited.
    pub differing: Vec<String>,
    /// When the build finished, in Unix milliseconds.
    pub built_at_ms: i64,
    /// Whether the window was built too. A note from before there was one does not say.
    #[serde(default)]
    pub window: bool,
}

/// The staging folder, `<data>/upgrade/`.
#[derive(Debug, Clone)]
pub struct Staging {
    root: PathBuf,
}

impl Staging {
    /// The staging folder of these paths.
    pub fn new(paths: &Paths) -> Self {
        Self {
            root: paths.upgrade(),
        }
    }

    /// The throwaway worktree of `origin/main`; empty between builds.
    fn src(&self) -> PathBuf {
        self.root.join("src")
    }

    /// Cargo's target directory, kept between builds so they are incremental.
    fn target_dir(&self) -> PathBuf {
        self.root.join("target")
    }

    /// The last build's output.
    pub fn log(&self) -> PathBuf {
        self.root.join("build.log")
    }

    fn lock(&self) -> PathBuf {
        self.root.join("build.lock")
    }

    fn staged_dir(&self) -> PathBuf {
        self.root.join("staged")
    }

    /// The staged binary.
    pub fn binary(&self) -> PathBuf {
        self.staged_dir().join("dovetail")
    }

    /// The staged window, when the build has one.
    fn window(&self) -> PathBuf {
        self.staged_dir().join(WINDOW)
    }

    fn ready_file(&self) -> PathBuf {
        self.staged_dir().join("ready.json")
    }

    /// The staged build, if one is complete: the binary and its note both exist and parse.
    pub fn ready(&self) -> Option<Ready> {
        if !self.binary().is_file() {
            return None;
        }
        let text = fs::read_to_string(self.ready_file()).ok()?;
        let ready: Ready = serde_json::from_str(&text)
            .inspect_err(|e| {
                tracing::warn!("upgrade: unreadable {}: {e}", self.ready_file().display())
            })
            .ok()?;
        (!ready.window || self.window().is_file()).then_some(ready)
    }

    /// The staged build, if it can replace what is installed at `install`. One built before the
    /// window was installed cannot, as the two would then differ: it is forgotten.
    pub fn ready_for(&self, install: &Path) -> Option<Ready> {
        let ready = self.ready()?;
        if ready.window || !window_installed(install) {
            return Some(ready);
        }
        tracing::warn!("upgrade: dropping a staged build without the window that is installed now");
        self.clear();
        None
    }

    /// Forgets the staged build. The note goes first, so a half-removed build never reads as
    /// ready.
    pub fn clear(&self) {
        for path in [self.ready_file(), self.binary(), self.window()] {
            if let Err(e) = fs::remove_file(&path)
                && e.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!("upgrade: removing {}: {e}", path.display());
            }
        }
    }
}

/// What can go wrong outside a build step.
#[derive(Debug, thiserror::Error)]
pub enum UpgradeError {
    /// `$HOME` is not set, so the install path is unknown.
    #[error("HOME is not set, so the install path (~/.local/bin/dovetail) is unknown")]
    NoHome,
    /// The folder is not a Dovetail checkout.
    #[error(
        "{0} is not a Dovetail checkout (no crates/dovetail); run upgrade from a project that is"
    )]
    NotDovetail(PathBuf),
    /// The running binary is not the installed one.
    #[error("this is not the installed Dovetail ({0}); upgrade only replaces the installed binary")]
    NotInstalled(PathBuf),
    /// Another build is running.
    #[error("another upgrade is already building (pid {0})")]
    Busy(u32),
    /// The second program could not be replaced, and then the first not be put back.
    #[error(
        "{cause}. Then {} could not be put back ({source}): its old program is {}",
        .program.display(), .kept.display()
    )]
    HalfDone {
        /// Why the second was not replaced.
        cause: Box<UpgradeError>,
        /// The program that is new now, while the other is old.
        program: PathBuf,
        /// Its old copy.
        kept: PathBuf,
        /// Why it could not be put back.
        source: io::Error,
    },
    /// A file operation failed.
    #[error("{what}: {source}")]
    Io {
        /// What was being done.
        what: String,
        /// The cause.
        source: io::Error,
    },
}

fn io_err(what: impl Into<String>) -> impl FnOnce(io::Error) -> UpgradeError {
    let what = what.into();
    move |source| UpgradeError::Io { what, source }
}

/// A process to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    /// The program, looked up on `PATH`.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Where it runs.
    pub cwd: PathBuf,
    /// Extra environment.
    pub env: Vec<(String, String)>,
    /// Append its stdout and stderr here; `None` captures stdout and returns it.
    pub log: Option<PathBuf>,
}

/// Why a process did not succeed.
#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    /// The program could not be started.
    #[error("could not start {program}: {source}")]
    Spawn {
        /// The program.
        program: String,
        /// The cause.
        source: io::Error,
    },
    /// It exited with a failure.
    #[error("{program} exited with {}", .code.map_or("a signal".to_owned(), |c| format!("status {c}")))]
    Failed {
        /// The program.
        program: String,
        /// Its exit code, if it had one.
        code: Option<i32>,
    },
    /// The app is quitting; the process was killed.
    #[error("cancelled")]
    Cancelled,
    /// Reading its output or its log failed.
    #[error("{0}")]
    Io(#[from] io::Error),
}

/// Runs processes. The real one is [`SystemExec`]; tests use a fake.
pub trait Exec: Send + Sync {
    /// Runs `call` to the end, or kills it when `cancel` is set. Returns its stdout when
    /// `call.log` is `None`, else an empty string.
    fn run(&self, call: &Call, cancel: &AtomicBool) -> Result<String, ExecError>;
}

/// Runs real processes, each in its own process group so a cancel kills cargo's compilers too,
/// and always waits for the child.
#[derive(Debug, Default)]
pub struct SystemExec;

impl Exec for SystemExec {
    fn run(&self, call: &Call, cancel: &AtomicBool) -> Result<String, ExecError> {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(&call.program);
        command
            .args(&call.args)
            .current_dir(&call.cwd)
            .envs(call.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .process_group(0);
        match &call.log {
            Some(log) => {
                let file = fs::OpenOptions::new().create(true).append(true).open(log)?;
                command.stdout(file.try_clone()?).stderr(file);
            }
            None => {
                command.stdout(Stdio::piped()).stderr(Stdio::null());
            }
        }
        let mut child = command.spawn().map_err(|source| ExecError::Spawn {
            program: call.program.clone(),
            source,
        })?;
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                kill_group(&mut child);
                // Reaped, whatever the signal did.
                let _ = child.wait();
                return Err(ExecError::Cancelled);
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(POLL),
                Err(e) => {
                    kill_group(&mut child);
                    let _ = child.wait();
                    return Err(e.into());
                }
            }
        };
        if !status.success() {
            return Err(ExecError::Failed {
                program: call.program.clone(),
                code: status.code(),
            });
        }
        let mut out = String::new();
        if let Some(mut stdout) = child.stdout.take() {
            io::Read::read_to_string(&mut stdout, &mut out)?;
        }
        Ok(out)
    }
}

fn kill_group(child: &mut std::process::Child) {
    use rustix::process::{Pid, Signal, kill_process_group};
    if kill_process_group(Pid::from_child(child), Signal::KILL).is_err() {
        let _ = child.kill();
    }
}

/// A build that did not produce a staged binary.
#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    /// Something outside the steps: the checkout, the lock, a file.
    #[error(transparent)]
    Upgrade(#[from] UpgradeError),
    /// A step failed; `tail` is the end of its output.
    #[error("{step} failed ({cause}){}", if .tail.is_empty() { String::new() } else { format!(":\n{tail}") })]
    Step {
        /// What was being done: `fetching origin/main`, `cargo build`.
        step: &'static str,
        /// Why it failed.
        cause: ExecError,
        /// The last [`BUILD_TAIL_LINES`] lines of the build's output.
        tail: String,
    },
    /// npm is not installed.
    #[error(
        "the window is installed, and building it needs Node: `npm` was not found. Install \
         Node.js 22 or newer with npm, then upgrade again"
    )]
    NoNode,
    /// The web engine's development files are not installed (Linux).
    #[error(
        "the window is installed, and building it needs the development files of the web engine, \
         WebKitGTK 4.1 (`{WEB_ENGINE}`): `pkg-config` did not find them. Install them \
         (Arch: webkit2gtk-4.1; Debian and Ubuntu: libwebkit2gtk-4.1-dev), then upgrade again"
    )]
    NoWebEngine,
    /// The source has no window to build.
    #[error("the window is installed, and this source has none ({PAGE} is missing)")]
    NoWindowSource,
    /// The app quit while building.
    #[error("the build was cancelled")]
    Cancelled,
}

/// The web engine on Linux, as `pkg-config` calls it. macOS has its own.
const WEB_ENGINE: &str = "webkit2gtk-4.1";

/// What [`build`] needs to know.
#[derive(Debug, Clone)]
pub struct BuildRequest {
    /// The Dovetail checkout: the project's main checkout.
    pub repo: PathBuf,
    /// What to build.
    pub source: Source,
    /// The config folder, whose installed role prompts and recipe are compared with the new
    /// build's.
    pub config_dir: PathBuf,
    /// Where the project's installed recipe lives, to compare `config/projects/dovetail.toml`
    /// with.
    pub recipe: Option<PathBuf>,
    /// Build the window too ([`window_installed`]).
    pub window: bool,
}

/// Builds the next binary into `staging`. Blocking; run it on a thread. Nothing outside
/// `staging` changes except git's bookkeeping in `request.repo` (a fetch, a short-lived
/// worktree) and, for a local build with a window, the page's build folders there; and the installed binary is never touched.
pub fn build(
    exec: &dyn Exec,
    staging: &Staging,
    request: &BuildRequest,
    cancel: &AtomicBool,
    now_ms: i64,
) -> Result<Ready, BuildError> {
    if !request.repo.join("crates/dovetail/Cargo.toml").is_file() {
        return Err(UpgradeError::NotDovetail(request.repo.clone()).into());
    }
    fs::create_dir_all(&staging.root).map_err(io_err("creating the staging folder"))?;
    let _lock = BuildLock::acquire(&staging.lock())?;
    staging.clear();
    fs::create_dir_all(staging.staged_dir()).map_err(io_err("creating the staging folder"))?;
    fs::write(staging.log(), "").map_err(io_err("clearing the build log"))?;

    let result = build_in_lock(exec, staging, request, cancel, now_ms);
    if request.source == Source::OriginMain {
        remove_worktree(exec, staging, request);
    }
    result
}

fn build_in_lock(
    exec: &dyn Exec,
    staging: &Staging,
    request: &BuildRequest,
    cancel: &AtomicBool,
    now_ms: i64,
) -> Result<Ready, BuildError> {
    let log = staging.log();
    let step = |step: &'static str, call: Call| {
        exec.run(&call, cancel).map_err(|cause| match cause {
            ExecError::Cancelled => BuildError::Cancelled,
            cause => BuildError::Step {
                step,
                cause,
                tail: tail(&log, BUILD_TAIL_LINES),
            },
        })
    };
    let git = |cwd: &Path, args: &[&str], log: bool, env: Vec<(String, String)>| Call {
        program: "git".into(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        cwd: cwd.to_owned(),
        env,
        log: log.then(|| staging.log()),
    };

    let (src, label) = match request.source {
        Source::OriginMain => {
            // A worktree left by a build that was killed.
            remove_worktree(exec, staging, request);
            let fetch_env =
                crate::worktree_info::fetch_env(std::env::var("GIT_SSH_COMMAND").ok().as_deref())
                    .into_iter()
                    .map(|(k, v)| (k.to_owned(), v))
                    .collect();
            step(
                "fetching origin/main",
                git(
                    &request.repo,
                    &["fetch", "--quiet", "origin", SOURCE_BRANCH],
                    true,
                    fetch_env,
                ),
            )?;
            let src = staging.src();
            let src_arg = src.to_string_lossy().into_owned();
            let remote = format!("origin/{SOURCE_BRANCH}");
            step(
                "checking out origin/main",
                git(
                    &request.repo,
                    &["worktree", "add", "--detach", &src_arg, &remote],
                    true,
                    Vec::new(),
                ),
            )?;
            (src, None)
        }
        Source::Local => (request.repo.clone(), Some("local checkout")),
    };
    let id = step(
        "reading the commit",
        git(&src, &["rev-parse", "--short", "HEAD"], false, Vec::new()),
    )?;
    let source = match label {
        Some(label) => format!("{} ({label})", id.trim()),
        None => id.trim().to_owned(),
    };

    // The page first: it is quick, and what is missing on this computer shows before the long part.
    if request.window {
        build_page(&src, &log, step)?;
    }
    let target_dir = staging.target_dir();
    let cargo = |package: &str| Call {
        program: "cargo".into(),
        args: ["build", "--release", "--locked", "--package", package]
            .map(String::from)
            .to_vec(),
        cwd: src.clone(),
        env: vec![(
            "CARGO_TARGET_DIR".into(),
            target_dir.to_string_lossy().into_owned(),
        )],
        log: Some(log.clone()),
    };
    // One after the other: linking both at once would need twice the memory.
    step("cargo build", cargo("dovetail"))?;
    if request.window {
        step("cargo build of the window", cargo(WINDOW))?;
    }

    let stage = |name: &str, staged: PathBuf| {
        let built = target_dir.join("release").join(name);
        let partial = staging.staged_dir().join(format!("{name}.partial"));
        fs::copy(&built, &partial).map_err(io_err(format!("copying {}", built.display())))?;
        fs::rename(&partial, staged).map_err(io_err("staging the binary"))
    };
    stage("dovetail", staging.binary())?;
    if request.window {
        stage(WINDOW, staging.window())?;
    }

    let ready = Ready {
        source,
        differing: differing(&src, &request.config_dir, request.recipe.as_deref()),
        built_at_ms: now_ms,
        window: request.window,
    };
    let text = serde_json::to_string(&ready).map_err(|e| io_err("writing the note")(e.into()))?;
    fs::write(staging.ready_file(), text).map_err(io_err("writing the note"))?;
    Ok(ready)
}

/// Builds the window's page in the checkout `src`, which the window's own build puts into the
/// program. The same steps as `scripts/install.sh`.
fn build_page(
    src: &Path,
    log: &Path,
    step: impl Fn(&'static str, Call) -> Result<String, BuildError>,
) -> Result<(), BuildError> {
    let page = src.join(PAGE);
    if !page.join("package.json").is_file() {
        return Err(BuildError::NoWindowSource);
    }
    let call = |program: &str, args: &[&str]| Call {
        program: program.into(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        cwd: page.clone(),
        env: Vec::new(),
        log: Some(log.to_owned()),
    };
    if !cfg!(target_os = "macos") {
        let look = call("pkg-config", &["--exists", WEB_ENGINE]);
        step("looking for the web engine", look).map_err(|e| match e {
            BuildError::Step { .. } => BuildError::NoWebEngine,
            e => e,
        })?;
    }
    let packages = call("npm", &["ci", "--no-audit", "--no-fund"]);
    step("fetching the page's packages (npm ci)", packages).map_err(|e| match e {
        BuildError::Step {
            cause: ExecError::Spawn { source, .. },
            ..
        } if source.kind() == io::ErrorKind::NotFound => BuildError::NoNode,
        e => e,
    })?;
    let build = call("npm", &["run", "build"]);
    step("building the page (npm run build)", build)?;
    Ok(())
}

/// Removes the throwaway worktree, best effort: the next build starts clean either way.
fn remove_worktree(exec: &dyn Exec, staging: &Staging, request: &BuildRequest) {
    let src = staging.src();
    if !src.exists() {
        return;
    }
    // Never cancelled: cleanup must still run when the build itself was.
    let never = AtomicBool::new(false);
    let remove = Call {
        program: "git".into(),
        args: vec![
            "worktree".into(),
            "remove".into(),
            "--force".into(),
            src.to_string_lossy().into_owned(),
        ],
        cwd: request.repo.clone(),
        env: Vec::new(),
        log: None,
    };
    if let Err(e) = exec.run(&remove, &never) {
        tracing::warn!("upgrade: removing the throwaway worktree: {e}");
    }
    if src.exists()
        && let Err(e) = fs::remove_dir_all(&src)
    {
        tracing::warn!("upgrade: removing {}: {e}", src.display());
    }
    let prune = Call {
        args: vec!["worktree".into(), "prune".into()],
        ..remove
    };
    if let Err(e) = exec.run(&prune, &never) {
        tracing::warn!("upgrade: pruning worktrees: {e}");
    }
}

/// The last `lines` lines of the file, or nothing when it cannot be read.
fn tail(path: &Path, lines: usize) -> String {
    let Ok(text) = fs::read_to_string(path) else {
        return String::new();
    };
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Role prompts, skill files and the recipe of the new build whose installed copy is missing or
/// different.
fn differing(src: &Path, config_dir: &Path, recipe: Option<&Path>) -> Vec<String> {
    let mut out = Vec::new();
    let differs = |new: &Path, installed: &Path| match (fs::read(new), fs::read(installed)) {
        (Ok(a), Ok(b)) => a != b,
        (Ok(_), Err(_)) => true,
        // Nothing to compare: not a difference to report.
        (Err(_), _) => false,
    };
    if let Ok(entries) = fs::read_dir(src.join("config/roles")) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if Path::new(&name).extension().is_some_and(|e| e == "md")
                && differs(&entry.path(), &config_dir.join("roles").join(&name))
            {
                out.push(format!("roles/{}", name.to_string_lossy()));
            }
        }
    }
    for file in files_under(&src.join("config/skills"), Path::new("skills")) {
        if differs(&src.join("config").join(&file), &config_dir.join(&file)) {
            out.push(file.to_string_lossy().into_owned());
        }
    }
    if let Some(recipe) = recipe
        && differs(&src.join("config/projects/dovetail.toml"), recipe)
    {
        out.push("projects/dovetail.toml".into());
    }
    out.sort();
    out
}

/// Every file in folder `dir` and the folders below it, as paths under `name`. A folder that cannot
/// be read has none.
fn files_under(dir: &Path, name: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = name.join(entry.file_name());
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            out.extend(files_under(&entry.path(), &name));
        } else {
            out.push(name);
        }
    }
    out
}

/// Held while a build runs, so the app and `dovetail upgrade` never build into the staging
/// folder at once.
struct BuildLock {
    path: PathBuf,
}

impl BuildLock {
    fn acquire(path: &Path) -> Result<Self, UpgradeError> {
        for _ in 0..2 {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
            {
                Ok(mut file) => {
                    let _ = write!(file, "{}", std::process::id());
                    return Ok(Self {
                        path: path.to_owned(),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let pid = fs::read_to_string(path)
                        .ok()
                        .and_then(|t| t.trim().parse::<u32>().ok());
                    match pid {
                        // One that cannot be checked may still be building.
                        Some(pid) if proc::is_alive(pid).unwrap_or(true) => {
                            return Err(UpgradeError::Busy(pid));
                        }
                        // Left by a build that died.
                        _ => {
                            fs::remove_file(path).map_err(io_err("removing a stale build lock"))?;
                        }
                    }
                }
                Err(e) => return Err(io_err("taking the build lock")(e)),
            }
        }
        Err(UpgradeError::Busy(0))
    }
}

impl Drop for BuildLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// What is running the installed binary: pids of processes whose executable it is (the app, and
/// the `dovetail mcp` and `dovetail hook` helpers its sessions start), and sockets in `runtime`
/// something answers on (an app, which `dovetail add` and the bridges talk to). `own_pid` is
/// left out: the caller is about to hand over. When the processes cannot be listed, that is a
/// blocker too.
pub fn running_blockers(install: &Path, runtime: &Path, own_pid: u32) -> Vec<String> {
    blockers_among(proc::executables(), install, runtime, own_pid)
}

/// [`running_blockers`], given each process's executable (symlinks resolved).
fn blockers_among(
    processes: Result<Vec<(u32, PathBuf)>, ProcError>,
    install: &Path,
    runtime: &Path,
    own_pid: u32,
) -> Vec<String> {
    let mut found = Vec::new();
    if let Ok(real) = install.canonicalize() {
        match processes {
            Ok(processes) => found.extend(
                processes
                    .iter()
                    .filter(|(pid, exe)| *pid != own_pid && *exe == real)
                    .map(|(pid, _)| format!("pid {pid}")),
            ),
            Err(e) => found.push(e.to_string()),
        }
    }
    found.extend(
        answering_sockets(runtime)
            .iter()
            .map(|p| p.display().to_string()),
    );
    found.sort();
    found
}

/// The sockets in `runtime` something answers on: an app is open there (`<project>.sock` is the
/// app of that project). A crash can leave a stale file: only a socket something accepts on
/// counts.
pub fn answering_sockets(runtime: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Ok(entries) = fs::read_dir(runtime) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "sock") && UnixStream::connect(&path).is_ok() {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// What [`install_staged`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Swap {
    /// The staged binary now is the installed one.
    Installed(Ready),
    /// Nothing was staged.
    NothingStaged,
}

/// Why the staged binary was not installed.
#[derive(Debug, thiserror::Error)]
pub enum SwapError {
    /// Something still runs the installed binary. The build stays staged.
    #[error("not installed, still running: {}", .0.join(", "))]
    Blocked(Vec<String>),
    /// Copying or renaming failed. What is installed is unchanged, but for
    /// [`UpgradeError::HalfDone`].
    #[error(transparent)]
    Upgrade(#[from] UpgradeError),
}

/// Where the swap looks for what still runs.
#[derive(Debug, Clone)]
pub struct SwapGuard {
    /// Where the app sockets live.
    pub runtime: PathBuf,
    /// The caller's pid, which does not count.
    pub own_pid: u32,
    /// How long to wait for things to exit (the app's own helpers, at a quit) before giving up.
    pub wait: Duration,
}

/// Renames the staged binary over `install`, unless something runs it ([`running_blockers`]). The
/// binary is first copied next to the target, so the rename is atomic and works across
/// filesystems. An installed window is replaced with it, both or neither; one that is open keeps
/// running its old program. The staged build is forgotten once installed.
pub fn install_staged(
    staging: &Staging,
    install: &Path,
    guard: &SwapGuard,
) -> Result<Swap, SwapError> {
    install_unless(staging, install, guard, || {
        running_blockers(install, &guard.runtime, guard.own_pid)
    })
}

/// [`install_staged`], asking `blockers` what still runs.
fn install_unless(
    staging: &Staging,
    install: &Path,
    guard: &SwapGuard,
    blockers: impl Fn() -> Vec<String>,
) -> Result<Swap, SwapError> {
    let Some(ready) = staging.ready_for(install) else {
        return Ok(Swap::NothingStaged);
    };
    let deadline = Instant::now() + guard.wait;
    loop {
        let running = blockers();
        if running.is_empty() {
            break;
        }
        if Instant::now() >= deadline {
            return Err(SwapError::Blocked(running));
        }
        std::thread::sleep(POLL);
    }
    let dir = install.parent().ok_or(UpgradeError::NoHome)?;
    fs::create_dir_all(dir).map_err(io_err(format!("creating {}", dir.display())))?;
    let window = window_installed(install).then(|| (staging.window(), window_path(install)));
    replace(
        window.as_ref().map(|(new, old)| (&**new, &**old)),
        (&staging.binary(), install),
        guard.own_pid,
    )?;
    staging.clear();
    Ok(Swap::Installed(ready))
}

/// Puts the new programs (each a new file and the program it replaces) in place: `first`, if
/// there is one, then `last`. All are copied next to their targets before any is replaced, and
/// when `last` fails, `first` goes back.
fn replace(
    first: Option<(&Path, &Path)>,
    last: (&Path, &Path),
    pid: u32,
) -> Result<(), UpgradeError> {
    let beside = |program: &Path, what: &str| {
        let name = program.file_name().unwrap_or_default().to_string_lossy();
        program.with_file_name(format!(".{name}.{what}-{pid}"))
    };
    let copy = |from: &Path, to: &Path| {
        fs::copy(from, to).map_err(io_err(format!("copying to {}", to.display())))
    };
    let put = |program: &Path| {
        fs::rename(beside(program, "upgrade"), program)
            .map_err(io_err(format!("replacing {}", program.display())))
    };
    let swap = || {
        for (new, program) in first.into_iter().chain([last]) {
            copy(new, &beside(program, "upgrade"))?;
        }
        let Some((_, first)) = first else {
            return put(last.1);
        };
        let old = beside(first, "old");
        copy(first, &old)?;
        put(first)?;
        put(last.1).map_err(|cause| match fs::rename(&old, first) {
            Ok(()) => cause,
            Err(source) => UpgradeError::HalfDone {
                cause: Box::new(cause),
                program: first.to_owned(),
                kept: old.clone(),
                source,
            },
        })
    };
    let result = swap();
    for (_, program) in first.into_iter().chain([last]) {
        let _ = fs::remove_file(beside(program, "upgrade"));
        if !matches!(result, Err(UpgradeError::HalfDone { .. })) {
            let _ = fs::remove_file(beside(program, "old"));
        }
    }
    result
}

#[cfg(test)]
mod tests;
