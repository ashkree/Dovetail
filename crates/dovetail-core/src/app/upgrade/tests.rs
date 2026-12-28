//! Staging, build and swap with a fake [`Exec`]; nothing here runs git or cargo.

use std::io::Write;
use std::sync::Mutex;

use super::*;

/// Records every call and plays git and cargo: a worktree add creates `src` with role prompts,
/// cargo writes a binary into `CARGO_TARGET_DIR`.
struct Fake {
    calls: Mutex<Vec<String>>,
    /// Fail the call that starts with this (`cargo`, `git fetch`) with output in the log; a
    /// program of [`Fake::missing`] is not there at all.
    fail: Option<&'static str>,
    cancel_cargo: bool,
    missing: Option<&'static str>,
}

impl Fake {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            fail: None,
            cancel_cargo: false,
            missing: None,
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl Exec for Fake {
    fn run(&self, call: &Call, _cancel: &AtomicBool) -> Result<String, ExecError> {
        let line = format!("{} {}", call.program, call.args.join(" "));
        self.calls.lock().unwrap().push(line.clone());
        let write_log = |text: &str| {
            if let Some(log) = &call.log {
                let mut f = fs::OpenOptions::new().append(true).open(log).unwrap();
                writeln!(f, "{text}").unwrap();
            }
        };
        let failed = || ExecError::Failed {
            program: call.program.clone(),
            code: Some(101),
        };
        if self.missing == Some(&*call.program) {
            return Err(ExecError::Spawn {
                program: call.program.clone(),
                source: io::ErrorKind::NotFound.into(),
            });
        }
        if self.fail.is_some_and(|f| f != "cargo" && line == f) {
            write_log("it broke");
            return Err(failed());
        }
        if call.program == "cargo" {
            if self.cancel_cargo {
                return Err(ExecError::Cancelled);
            }
            if self.fail == Some("cargo") {
                for i in 0..30 {
                    write_log(&format!("error line {i}"));
                }
                return Err(failed());
            }
            let target = call
                .env
                .iter()
                .find(|(k, _)| k == "CARGO_TARGET_DIR")
                .map(|(_, v)| PathBuf::from(v))
                .unwrap();
            fs::create_dir_all(target.join("release")).unwrap();
            let package = call.args.last().unwrap();
            fs::write(target.join("release").join(package), "new binary").unwrap();
            return Ok(String::new());
        }
        if line.starts_with("git fetch") && self.fail == Some("git fetch") {
            write_log("fatal: could not read from remote");
            return Err(failed());
        }
        if line.starts_with("git worktree add") {
            let src = PathBuf::from(&call.args[3]);
            fs::create_dir_all(src.join(PAGE)).unwrap();
            fs::write(src.join(PAGE).join("package.json"), "{}").unwrap();
            fs::create_dir_all(src.join("config/roles")).unwrap();
            fs::write(src.join("config/roles/slice.md"), "new slice prompt").unwrap();
            fs::write(src.join("config/roles/coordinator.md"), "same").unwrap();
            fs::create_dir_all(src.join("config/skills/edited/scripts")).unwrap();
            fs::write(src.join("config/skills/edited/SKILL.md"), "same").unwrap();
            fs::write(src.join("config/skills/edited/scripts/run.sh"), "new").unwrap();
            fs::create_dir_all(src.join("config/skills/new")).unwrap();
            fs::write(src.join("config/skills/new/SKILL.md"), "new").unwrap();
            fs::create_dir_all(src.join("config/projects")).unwrap();
            fs::write(src.join("config/projects/dovetail.toml"), "recipe").unwrap();
        }
        if line.starts_with("git worktree remove") {
            let _ = fs::remove_dir_all(&call.args[3]);
        }
        if line.starts_with("git rev-parse") {
            return Ok("abc1234\n".into());
        }
        Ok(String::new())
    }
}

struct Scratch {
    _dir: tempfile::TempDir,
    paths: Paths,
    repo: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let paths = Paths {
            data: root.join("data"),
            config: root.join("config"),
            state: root.join("state"),
            runtime: root.join("run"),
        };
        let repo = root.join("repo");
        fs::create_dir_all(repo.join("crates/dovetail")).unwrap();
        fs::write(repo.join("crates/dovetail/Cargo.toml"), "").unwrap();
        fs::create_dir_all(paths.config.join("roles")).unwrap();
        fs::write(paths.config.join("roles/coordinator.md"), "same").unwrap();
        fs::write(paths.config.join("roles/slice.md"), "my edited prompt").unwrap();
        let skill = paths.config.join("skills/edited");
        fs::create_dir_all(skill.join("scripts")).unwrap();
        fs::write(skill.join("SKILL.md"), "same").unwrap();
        fs::write(skill.join("scripts/run.sh"), "mine").unwrap();
        // The user's own skill is not Dovetail's to compare.
        fs::create_dir_all(paths.config.join("skills/own")).unwrap();
        fs::write(paths.config.join("skills/own/SKILL.md"), "own").unwrap();
        fs::create_dir_all(&paths.runtime).unwrap();
        Self {
            _dir: dir,
            paths,
            repo,
        }
    }

    fn request(&self, source: Source) -> BuildRequest {
        BuildRequest {
            repo: self.repo.clone(),
            source,
            config_dir: self.paths.config.clone(),
            recipe: Some(self.paths.recipe("dovetail")),
            window: false,
        }
    }

    fn staging(&self) -> Staging {
        Staging::new(&self.paths)
    }
}

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn building_origin_main_stages_the_binary_and_notes_what_differs() {
    let s = Scratch::new();
    let fake = Fake::new();
    let ready = build(
        &fake,
        &s.staging(),
        &s.request(Source::OriginMain),
        &no_cancel(),
        42,
    )
    .expect("build");

    assert_eq!(ready.source, "abc1234");
    assert_eq!(ready.built_at_ms, 42);
    // The edited prompt and skill file, the skill not installed yet and the missing recipe differ;
    // the unchanged files do not.
    assert_eq!(
        ready.differing,
        [
            "projects/dovetail.toml",
            "roles/slice.md",
            "skills/edited/scripts/run.sh",
            "skills/new/SKILL.md"
        ]
    );
    assert_eq!(
        fs::read_to_string(s.staging().binary()).unwrap(),
        "new binary"
    );
    assert_eq!(s.staging().ready(), Some(ready));

    let calls = fake.calls();
    let position = |prefix: &str| calls.iter().position(|c| c.starts_with(prefix)).unwrap();
    assert!(position("git fetch --quiet origin main") < position("git worktree add --detach"));
    assert!(position("git worktree add --detach") < position("cargo build --release --locked"));
    assert!(calls.iter().any(|c| c.ends_with("origin/main")));
    // No window is installed, so nothing of it is built: no Node needed.
    assert!(
        !calls
            .iter()
            .any(|c| c.contains("npm") || c.contains(WINDOW))
    );
    // The throwaway worktree is gone and the lock released.
    assert!(!s.staging().src().exists());
    assert!(!s.staging().lock().exists());
}

#[test]
fn a_local_build_uses_the_checkout_and_says_so() {
    let s = Scratch::new();
    let fake = Fake::new();
    let ready = build(
        &fake,
        &s.staging(),
        &s.request(Source::Local),
        &no_cancel(),
        1,
    )
    .unwrap();

    assert_eq!(ready.source, "abc1234 (local checkout)");
    assert!(fake.calls().iter().all(|c| !c.starts_with("git fetch")));
    assert!(fake.calls().iter().all(|c| !c.starts_with("git worktree")));
}

#[test]
fn a_failed_build_reports_the_tail_and_stages_nothing() {
    let s = Scratch::new();
    let mut fake = Fake::new();
    fake.fail = Some("cargo");
    let staging = s.staging();
    // An earlier staged build is forgotten when a new build starts.
    fs::create_dir_all(staging.staged_dir()).unwrap();
    fs::write(staging.binary(), "old").unwrap();

    let err = build(
        &fake,
        &staging,
        &s.request(Source::OriginMain),
        &no_cancel(),
        1,
    )
    .expect_err("cargo failed");
    let text = err.to_string();
    assert!(
        text.starts_with("cargo build failed (cargo exited with status 101)"),
        "{text}"
    );
    assert!(text.contains("error line 29"));
    assert!(
        !text.contains("error line 9\n"),
        "only the last {BUILD_TAIL_LINES} lines"
    );
    assert_eq!(staging.ready(), None);
    assert!(
        !staging.src().exists(),
        "the worktree is removed after a failure too"
    );
}

#[test]
fn a_fetch_failure_names_the_step() {
    let s = Scratch::new();
    let mut fake = Fake::new();
    fake.fail = Some("git fetch");
    let err = build(
        &fake,
        &s.staging(),
        &s.request(Source::OriginMain),
        &no_cancel(),
        1,
    )
    .expect_err("fetch failed");
    assert!(err.to_string().starts_with("fetching origin/main failed"));
    assert!(err.to_string().contains("could not read from remote"));
}

#[test]
fn a_cancelled_build_is_not_an_error_item() {
    let s = Scratch::new();
    let mut fake = Fake::new();
    fake.cancel_cargo = true;
    let err = build(
        &fake,
        &s.staging(),
        &s.request(Source::OriginMain),
        &no_cancel(),
        1,
    )
    .expect_err("cancelled");
    assert!(matches!(err, BuildError::Cancelled));
    assert!(!s.staging().src().exists());
}

#[test]
fn a_folder_that_is_not_dovetail_is_refused_before_anything_runs() {
    let s = Scratch::new();
    fs::remove_file(s.repo.join("crates/dovetail/Cargo.toml")).unwrap();
    let fake = Fake::new();
    let err = build(
        &fake,
        &s.staging(),
        &s.request(Source::OriginMain),
        &no_cancel(),
        1,
    )
    .expect_err("not dovetail");
    assert!(matches!(
        err,
        BuildError::Upgrade(UpgradeError::NotDovetail(_))
    ));
    assert!(fake.calls().is_empty());
}

#[test]
fn two_builds_do_not_share_the_staging_folder() {
    let s = Scratch::new();
    let staging = s.staging();
    fs::create_dir_all(&staging.root).unwrap();
    // This very process holds the lock: it is alive.
    fs::write(staging.lock(), std::process::id().to_string()).unwrap();
    let err = build(
        &Fake::new(),
        &staging,
        &s.request(Source::OriginMain),
        &no_cancel(),
        1,
    )
    .expect_err("busy");
    assert!(matches!(err, BuildError::Upgrade(UpgradeError::Busy(_))));
    // A lock whose process is gone is taken over.
    fs::write(staging.lock(), "999999999").unwrap();
    build(
        &Fake::new(),
        &staging,
        &s.request(Source::OriginMain),
        &no_cancel(),
        1,
    )
    .unwrap();
}

struct Swapping {
    s: Scratch,
    install: PathBuf,
    /// The running processes, as `proc::executables` gives them.
    processes: Vec<(u32, PathBuf)>,
}

impl Swapping {
    fn new() -> Self {
        let s = Scratch::new();
        let install = s.paths.data.join("home/.local/bin/dovetail");
        fs::create_dir_all(install.parent().unwrap()).unwrap();
        fs::write(&install, "old binary").unwrap();
        build(
            &Fake::new(),
            &s.staging(),
            &s.request(Source::OriginMain),
            &no_cancel(),
            1,
        )
        .unwrap();
        Self {
            s,
            install,
            processes: Vec::new(),
        }
    }

    fn guard(&self) -> SwapGuard {
        SwapGuard {
            runtime: self.s.paths.runtime.clone(),
            own_pid: 100,
            wait: Duration::ZERO,
        }
    }

    /// Installs the staged build at `install`, unless one of `processes` or an app runs it.
    fn swap(&self, install: &Path) -> Result<Swap, SwapError> {
        let guard = self.guard();
        install_unless(&self.s.staging(), install, &guard, || {
            blockers_among(
                Ok(self.processes.clone()),
                install,
                &guard.runtime,
                guard.own_pid,
            )
        })
    }
}

#[test]
fn the_staged_binary_replaces_the_installed_one_and_is_forgotten() {
    let mut w = Swapping::new();
    // Our own process runs the installed binary too; it does not count.
    w.processes.push((100, w.install.canonicalize().unwrap()));
    // Another binary does not count either.
    w.processes.push((200, "/usr/bin/other".into()));

    let swap = w.swap(&w.install).expect("install");

    assert!(matches!(swap, Swap::Installed(r) if r.source == "abc1234"));
    assert_eq!(fs::read_to_string(&w.install).unwrap(), "new binary");
    assert_eq!(w.s.staging().ready(), None);
    // No temp file is left next to it.
    let left: Vec<_> = fs::read_dir(w.install.parent().unwrap()).unwrap().collect();
    assert_eq!(left.len(), 1);
}

#[test]
fn a_running_helper_blocks_the_swap_and_keeps_the_build_staged() {
    let mut w = Swapping::new();
    let real = w.install.canonicalize().unwrap();
    w.processes = vec![(300, real.clone()), (301, real)];

    let err = w.swap(&w.install).expect_err("blocked");

    assert!(
        matches!(&err, SwapError::Blocked(b) if b == &["pid 300", "pid 301"]),
        "{err}"
    );
    assert_eq!(fs::read_to_string(&w.install).unwrap(), "old binary");
    assert!(w.s.staging().ready().is_some());
}

#[test]
fn processes_that_cannot_be_listed_block_the_swap() {
    let w = Swapping::new();
    let unlisted = Err(ProcError::List(io::Error::other("no list")));
    assert_eq!(
        blockers_among(unlisted, &w.install, &w.s.paths.runtime, 100),
        ["could not list processes: no list"]
    );
}

#[test]
fn a_running_program_is_seen_by_its_executable() {
    let w = Swapping::new();
    // This test binary runs, and is not left out under another pid.
    let exe = std::env::current_exe().unwrap();
    let me = std::process::id();
    let blockers = running_blockers(&exe, &w.s.paths.runtime, 0);
    assert!(blockers.contains(&format!("pid {me}")), "{blockers:?}");
    let blockers = running_blockers(&exe, &w.s.paths.runtime, me);
    assert!(!blockers.contains(&format!("pid {me}")), "{blockers:?}");
}

#[test]
fn a_listening_app_socket_blocks_the_swap_but_a_stale_one_does_not() {
    let w = Swapping::new();
    let stale = w.s.paths.runtime.join("old.sock");
    drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
    w.swap(&w.install).expect("stale socket is no app");

    let w = Swapping::new();
    let live = w.s.paths.runtime.join("app.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&live).unwrap();
    let err = w.swap(&w.install).expect_err("blocked");
    assert!(matches!(&err, SwapError::Blocked(b) if b.len() == 1 && b[0].ends_with("app.sock")));
}

#[test]
fn nothing_staged_means_nothing_to_do() {
    let w = Swapping::new();
    w.s.staging().clear();
    assert_eq!(w.swap(&w.install).unwrap(), Swap::NothingStaged);
    assert_eq!(fs::read_to_string(&w.install).unwrap(), "old binary");
}

#[test]
fn a_first_install_creates_the_bin_folder() {
    let w = Swapping::new();
    let fresh = w.s.paths.data.join("fresh/.local/bin/dovetail");
    w.swap(&fresh).unwrap();
    assert_eq!(fs::read_to_string(fresh).unwrap(), "new binary");
}

#[test]
fn only_the_installed_binary_counts_as_installed() {
    let w = Swapping::new();
    let other = w.s.paths.data.join("target-debug-dovetail");
    fs::write(&other, "dev").unwrap();
    assert!(is_installed_binary(&w.install, &w.install));
    assert!(!is_installed_binary(&other, &w.install));
    assert!(!is_installed_binary(
        &w.install,
        &w.s.paths.data.join("missing")
    ));
}

/// [`Swapping`] with an installed window, and a build for it when `built`.
fn with_window(built: bool) -> (Swapping, PathBuf) {
    let w = Swapping::new();
    let window = window_path(&w.install);
    fs::write(&window, "old window").unwrap();
    if built {
        build_both(&w, &Fake::new()).expect("both build");
    }
    (w, window)
}

fn build_both(w: &Swapping, fake: &Fake) -> Result<Ready, BuildError> {
    let request = BuildRequest {
        window: window_installed(&w.install),
        ..w.s.request(Source::OriginMain)
    };
    build(fake, &w.s.staging(), &request, &no_cancel(), 1)
}

#[test]
fn an_installed_window_is_replaced_together_with_dovetail() {
    let (w, window) = with_window(true);
    w.swap(&w.install).expect("install");
    assert_eq!(fs::read_to_string(&w.install).unwrap(), "new binary");
    assert_eq!(fs::read_to_string(&window).unwrap(), "new binary");
    let left = fs::read_dir(window.parent().unwrap()).unwrap().count();
    assert_eq!(left, 2, "no copy is left beside them");
}

#[test]
fn when_dovetail_cannot_be_replaced_the_window_goes_back() {
    let (w, window) = with_window(true);
    // A folder in its place: the rename over it fails, after the window's went well.
    fs::remove_file(&w.install).unwrap();
    fs::create_dir(&w.install).unwrap();

    let err = w.swap(&w.install).expect_err("not replaced");

    assert!(err.to_string().starts_with("replacing "), "{err}");
    assert_eq!(fs::read_to_string(&window).unwrap(), "old window");
    assert!(w.s.staging().ready().is_some(), "the build stays staged");
    let left = fs::read_dir(window.parent().unwrap()).unwrap().count();
    assert_eq!(left, 2, "no copy is left beside them");
}

#[test]
fn a_window_that_cannot_be_built_stages_nothing_and_says_why() {
    let broken = |fail, missing| Fake {
        fail,
        missing,
        ..Fake::new()
    };
    let window_build = "cargo build --release --locked --package dovetail-gui";
    let mut cases = vec![
        (broken(None, Some("npm")), "needs Node"),
        (broken(Some("npm run build"), None), "it broke"),
        (
            broken(Some(window_build), None),
            "cargo build of the window",
        ),
    ];
    if !cfg!(target_os = "macos") {
        let no_engine = broken(Some("pkg-config --exists webkit2gtk-4.1"), None);
        cases.push((no_engine, "web engine"));
    }
    for (fake, why) in cases {
        let (w, _) = with_window(false);
        let err = build_both(&w, &fake).expect_err(why).to_string();
        assert!(err.contains(why), "{err}");
        assert_eq!(w.swap(&w.install).unwrap(), Swap::NothingStaged);
        assert_eq!(fs::read_to_string(&w.install).unwrap(), "old binary");
    }
}

#[test]
fn a_build_from_before_the_window_was_installed_is_not_used() {
    let (w, _) = with_window(false);
    assert!(w.s.staging().ready().is_some());
    assert_eq!(w.swap(&w.install).unwrap(), Swap::NothingStaged);
    assert_eq!(fs::read_to_string(&w.install).unwrap(), "old binary");
}
