#![doc = include_str!("../ARCHITECTURE.md")]

mod add;
mod heavy;
mod hook;
mod logging;
mod login;
mod mcp;
mod project;
mod tui;
mod upgrade;
mod usage;
mod worktrees;

use std::io::{self, BufWriter, Write};
use std::sync::LazyLock;

use anyhow::Result;
use clap::{Parser, Subcommand};
use dovetail_mock::{MockConfig, MockCore};

/// With the build, so that the window can tell whether this binary matches it.
static VERSION: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{} (build {})",
        env!("CARGO_PKG_VERSION"),
        dovetail_api::BUILD
    )
});

#[derive(Debug, Parser)]
#[command(
    name = "dovetail",
    version = VERSION.as_str(),
    about = "Keyboard-driven TUI for running many Claude Code agents on one project",
    args_conflicts_with_subcommands = true
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Use the built-in mock core instead of real sessions.
    #[arg(long)]
    mock: bool,

    /// Print the core's messages as JSON lines instead of opening the UI.
    #[arg(long, requires = "mock")]
    dump: bool,

    /// Mock seed (default 1); the same seed gives the same stream.
    #[arg(long, value_name = "N")]
    seed: Option<u64>,

    /// Mock pace: 1 is real time, 2 twice as fast (default 1).
    #[arg(long, value_name = "X", value_parser = parse_speed)]
    speed: Option<f64>,

    /// Events to print after the snapshot (default 200).
    #[arg(long, value_name = "N")]
    count: Option<usize>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Capture a task from the shell.
    Add(add::Args),
    /// Sign a Claude profile in or list profiles.
    Login(login::Args),
    /// Build origin/main (or this checkout) and install it.
    Upgrade(upgrade::Args),
    /// Show what used up your Claude and Gemini limits, and what went wrong.
    Usage(usage::Args),
    /// Move slice worktrees into each repo's `.worktrees/` (one-off).
    Worktrees(worktrees::Args),
    /// Open or manage a registered project (`dovetail project <id>`, or move/merge/rename-id/set-dir/rename-repo/add-repo).
    Project(project::Args),
    /// Run a check that needs much memory or time when it is its turn on this machine.
    Heavy(heavy::Args),
    /// Claude Code worktree hooks (internal).
    #[command(hide = true)]
    Hook(hook::Args),
}

fn parse_speed(value: &str) -> Result<f64, String> {
    let speed: f64 = value
        .parse()
        .map_err(|e| format!("bad --speed {value}: {e}"))?;
    if !(speed.is_finite() && speed > 0.0) {
        return Err("--speed must be above 0".to_owned());
    }
    Ok(speed)
}

fn dump(seed: u64, count: usize) -> Result<()> {
    let mut core = MockCore::new(MockConfig {
        seed,
        ..MockConfig::default()
    });
    let mut out = BufWriter::new(io::stdout().lock());
    for msg in core.connect() {
        writeln!(out, "{}", serde_json::to_string(&msg)?)?;
    }
    for _ in 0..count {
        let Some(next) = core.next_message() else {
            break;
        };
        writeln!(out, "{}", serde_json::to_string(&next.msg)?)?;
    }
    out.flush()?;
    Ok(())
}

fn main() -> Result<()> {
    // Dispatch `dovetail mcp` before clap parses (D42): keeps per-session MCP bridge startup fast
    // and ensures clap never writes help or errors to the MCP stdio channel.
    if std::env::args_os().nth(1).is_some_and(|a| a == "mcp") {
        return mcp::run();
    }

    let cli = Cli::parse();
    if let Some(command) = cli.command {
        return match command {
            Command::Add(args) => add::run(args),
            Command::Login(args) => login::run(args),
            Command::Upgrade(args) => upgrade::run(args),
            Command::Usage(args) => match usage::run(&args) {
                // Piped into `head`: the reader has seen enough.
                Err(e) if is_broken_pipe(&e) => Ok(()),
                other => other,
            },
            Command::Worktrees(args) => worktrees::run(args),
            Command::Project(args) => {
                if let Some((id, prompt)) = args.open_target() {
                    let id = id.to_owned();
                    let prompt = prompt.map(str::to_owned);
                    logging::init();
                    tui::run_real(Some(&id), prompt)
                } else if let Some(sub) = args.command {
                    project::run(sub)
                } else {
                    unreachable!("clap requires either a project id or a subcommand")
                }
            }
            Command::Heavy(args) => heavy::run(&args),
            Command::Hook(args) => hook::run(args),
        };
    }

    match (cli.mock, cli.dump) {
        (true, true) => match dump(cli.seed.unwrap_or(1), cli.count.unwrap_or(200)) {
            // Piped into `head` or `cmp`: the reader has seen enough.
            Err(e) if is_broken_pipe(&e) => Ok(()),
            other => other,
        },
        (false, true) => unreachable!("clap enforces --dump requires --mock"),
        (true, false) => {
            logging::init();
            tui::run_mock(cli.seed.unwrap_or(1), cli.speed.unwrap_or(1.0))
        }
        (false, false) => {
            logging::init();
            tui::run_real(None, None)
        }
    }
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("dovetail").chain(args.iter().copied()))
    }

    #[test]
    fn tui_and_mock_flags_parse() {
        let cli = parse(&[]).unwrap();
        assert!(cli.command.is_none());
        assert!(!cli.mock && !cli.dump);

        // `--project` was replaced by `dovetail project <id>`.
        assert!(parse(&["--project", "dovetail"]).is_err());

        let cli = parse(&["--mock", "--seed", "7", "--speed", "2.5"]).unwrap();
        assert!(cli.mock && !cli.dump);
        assert_eq!(cli.seed, Some(7));
        assert_eq!(cli.speed, Some(2.5));

        let cli = parse(&["--mock", "--dump", "--count", "42"]).unwrap();
        assert!(cli.mock && cli.dump);
        assert_eq!(cli.count, Some(42));
    }

    #[test]
    fn invalid_flag_combinations_fail() {
        assert!(parse(&["--project", "foo", "--mock"]).is_err());
        assert!(parse(&["--dump"]).is_err());
        assert!(parse(&["--mock", "--speed", "0"]).is_err());
        assert!(parse(&["--mock", "--speed", "-1"]).is_err());
        assert!(parse(&["--mock", "--speed", "NaN"]).is_err());
        assert!(parse(&["--mock", "add", "title"]).is_err());
    }

    #[test]
    fn project_open_and_exec_args_parse() {
        let cli = parse(&["project", "dovetail"]).unwrap();
        let Some(Command::Project(args)) = cli.command else {
            panic!("not project");
        };
        assert_eq!(args.open_target(), Some(("dovetail", None)));

        let cli = parse(&["project", "dovetail", "--initial-prompt", "check tests"]).unwrap();
        let Some(Command::Project(args)) = cli.command else {
            panic!("not project");
        };
        assert_eq!(args.open_target(), Some(("dovetail", Some("check tests"))));

        // Fallback for project ids matching a reserved subcommand name.
        let cli = parse(&["project", "open", "move"]).unwrap();
        let Some(Command::Project(args)) = cli.command else {
            panic!("not project open");
        };
        assert_eq!(args.open_target(), Some(("move", None)));

        let cli = parse(&["project", "open", "merge", "--initial-prompt", "hi"]).unwrap();
        let Some(Command::Project(args)) = cli.command else {
            panic!("not project open");
        };
        assert_eq!(args.open_target(), Some(("merge", Some("hi"))));

        // Bare `project` with no id or subcommand fails.
        assert!(parse(&["project"]).is_err());
        assert!(parse(&["project", "open"]).is_err());

        // `open_project_args` routes reserved names through `project open <id>` and forwards prompt.
        let to_strings = |v: Vec<std::ffi::OsString>| -> Vec<String> {
            v.into_iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            to_strings(tui::open_project_args("dovetail", None)),
            ["project", "dovetail"]
        );
        assert_eq!(
            to_strings(tui::open_project_args("dovetail", Some("fix tests"))),
            ["project", "dovetail", "--initial-prompt", "fix tests"]
        );
        assert_eq!(
            to_strings(tui::open_project_args("move", None)),
            ["project", "open", "move"]
        );
        assert_eq!(
            to_strings(tui::open_project_args("open", Some("hello"))),
            ["project", "open", "open", "--initial-prompt", "hello"]
        );
    }

    #[test]
    fn subcommands_parse() {
        let cli = parse(&["login", "--list"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Login(login::Args {
                profile: None,
                list: true
            }))
        ));

        let cli = parse(&["login", "work"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Login(login::Args {
                profile: Some(_),
                list: false
            }))
        ));
        assert!(parse(&["login"]).is_err());
        assert!(parse(&["login", "--list", "work"]).is_err());

        let cli = parse(&["upgrade"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Upgrade(upgrade::Args { local: false }))
        ));
        let cli = parse(&["upgrade", "--local"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Upgrade(upgrade::Args { local: true }))
        ));

        let cli = parse(&["hook", "worktree-create"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Hook(hook::Args {
                event: hook::HookEvent::WorktreeCreate
            }))
        ));
        let cli = parse(&["hook", "worktree-remove"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Hook(hook::Args {
                event: hook::HookEvent::WorktreeRemove
            }))
        ));
        let cli = parse(&[
            "worktrees",
            "migrate",
            "--project",
            "a",
            "--project",
            "b",
            "--skip",
            "helix",
            "--dry-run",
        ])
        .unwrap();
        let Some(Command::Worktrees(worktrees::Args {
            command: worktrees::WorktreesCommand::Migrate(m),
        })) = cli.command
        else {
            panic!("not worktrees migrate");
        };
        assert_eq!(m.projects, ["a", "b"]);
        assert_eq!(m.skip, ["helix"]);
        assert!(m.dry_run);
        let cli = parse(&["worktrees", "migrate"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Worktrees(worktrees::Args {
                command: worktrees::WorktreesCommand::Migrate(worktrees::MigrateArgs {
                    dry_run: false,
                    ..
                }),
            }))
        ));
        assert!(parse(&["worktrees"]).is_err());

        assert!(parse(&["hook"]).is_err());
        assert!(parse(&["hook", "other"]).is_err());

        let cli = parse(&["project", "move", "shop", "~/new/api"]).unwrap();
        let Some(Command::Project(project::Args {
            command: Some(project::Sub::Move(args)),
            ..
        })) = cli.command
        else {
            panic!("not a move");
        };
        assert_eq!(args.id, "shop");
        assert_eq!(args.path, std::path::PathBuf::from("~/new/api"));
        assert!(args.repo.is_none() && !args.dry_run && !args.force && !args.remove_link);
        let cli = parse(&[
            "project",
            "move",
            "shop",
            "--repo",
            "web",
            "/x",
            "--dry-run",
            "--force",
            "--remove-link",
        ])
        .unwrap();
        let Some(Command::Project(project::Args {
            command: Some(project::Sub::Move(args)),
            ..
        })) = cli.command
        else {
            panic!("not a move");
        };
        assert_eq!(args.repo.as_deref(), Some("web"));
        assert!(args.dry_run && args.force && args.remove_link);
        assert!(parse(&["project", "move", "shop"]).is_err());

        let cli = parse(&[
            "project",
            "merge",
            "ssgit",
            "ssgit-landing-page",
            "--drop-repos",
        ])
        .unwrap();
        let Some(Command::Project(project::Args {
            command: Some(project::Sub::Merge(args)),
            ..
        })) = cli.command
        else {
            panic!("not a merge");
        };
        assert_eq!(
            (args.from.as_str(), args.into.as_str()),
            ("ssgit", "ssgit-landing-page")
        );
        assert!(args.drop_repos && !args.dry_run);
        let cli = parse(&["project", "merge", "a", "b", "--dry-run"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Project(project::Args {
                command: Some(project::Sub::Merge(project::MergeArgs {
                    drop_repos: false,
                    dry_run: true,
                    ..
                })),
                ..
            }))
        ));
        assert!(parse(&["project", "merge", "a"]).is_err());

        let cli = parse(&[
            "project",
            "rename-id",
            "ssgit-landing-page",
            "ssgit",
            "--name",
            "ssgit",
        ])
        .unwrap();
        let Some(Command::Project(project::Args {
            command: Some(project::Sub::RenameId(args)),
            ..
        })) = cli.command
        else {
            panic!("not a rename-id");
        };
        assert_eq!(
            (args.id.as_str(), args.new_id.as_str()),
            ("ssgit-landing-page", "ssgit")
        );
        assert_eq!(args.name.as_deref(), Some("ssgit"));
        assert!(!args.dry_run);
        let cli = parse(&["project", "rename-id", "a", "b", "--dry-run"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Command::Project(project::Args {
                command: Some(project::Sub::RenameId(project::RenameIdArgs {
                    name: None,
                    dry_run: true,
                    ..
                })),
                ..
            }))
        ));
        assert!(parse(&["project", "rename-id", "a"]).is_err());
        assert!(parse(&["project"]).is_err());

        let cli = parse(&[
            "project",
            "set-dir",
            "ssgit",
            "~/Documents/ssgit",
            "--dry-run",
        ])
        .unwrap();
        let Some(Command::Project(project::Args {
            command: Some(project::Sub::SetDir(args)),
            ..
        })) = cli.command
        else {
            panic!("not a set-dir");
        };
        assert_eq!(
            args.path.as_deref(),
            Some(std::path::Path::new("~/Documents/ssgit"))
        );
        assert!(args.dry_run && !args.clear);
        assert!(matches!(
            parse(&["project", "set-dir", "a", "--clear"])
                .unwrap()
                .command,
            Some(Command::Project(project::Args {
                command: Some(project::Sub::SetDir(project::SetDirArgs {
                    path: None,
                    clear: true,
                    ..
                })),
                ..
            }))
        ));
        assert!(parse(&["project", "set-dir", "a"]).is_err());
        assert!(parse(&["project", "set-dir", "a", "/x", "--clear"]).is_err());

        let cli = parse(&[
            "project",
            "rename-repo",
            "ssgit",
            "ssgit-landing-page",
            "landing-page",
        ])
        .unwrap();
        let Some(Command::Project(project::Args {
            command: Some(project::Sub::RenameRepo(args)),
            ..
        })) = cli.command
        else {
            panic!("not a rename-repo");
        };
        assert_eq!(
            (args.id.as_str(), args.old.as_str(), args.new.as_str()),
            ("ssgit", "ssgit-landing-page", "landing-page")
        );
        assert!(!args.dry_run);
        assert!(parse(&["project", "rename-repo", "a", "b"]).is_err());

        let cli = parse(&[
            "project",
            "add-repo",
            "helix",
            "~/Documents/helix/projects/helix-v2",
            "--name",
            "helix-v2",
            "--dry-run",
        ])
        .unwrap();
        let Some(Command::Project(project::Args {
            command: Some(project::Sub::AddRepo(args)),
            ..
        })) = cli.command
        else {
            panic!("not an add-repo");
        };
        assert_eq!(args.id, "helix");
        assert_eq!(
            args.path,
            std::path::Path::new("~/Documents/helix/projects/helix-v2")
        );
        assert_eq!(args.name.as_deref(), Some("helix-v2"));
        assert!(args.dry_run);
        assert!(parse(&["project", "add-repo", "helix"]).is_err());
    }
}
