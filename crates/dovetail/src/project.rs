//! `dovetail project …`: changing a registered project from the shell (ADR 0033).
//!
//! `dovetail project move <id> [--repo <name>] <path>` re-points a repo the user moved: the same
//! checks and changes as `:project move` in the app (`dovetail_core::relocate`). It refuses while
//! Dovetail is open on the project, since the app holds the sessions it would change.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use dovetail_api::activity::{ActivityItem, ActivityKind};
use dovetail_core::app::upgrade::answering_sockets;
use dovetail_core::relocate::{self, MoveReport};
use dovetail_core::settings::paths::Paths;
use dovetail_core::storage::Db;
use dovetail_core::tracking::projects;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    pub command: Sub,
}

#[derive(Debug, clap::Subcommand)]
pub enum Sub {
    /// Re-point a repo you moved to its new folder (Dovetail never moves folders itself).
    Move(MoveArgs),
}

#[derive(Debug, clap::Args)]
pub struct MoveArgs {
    /// The project's id.
    #[arg(value_name = "ID")]
    pub id: String,
    /// The repo to move, by name; needed when the project has several.
    #[arg(long, value_name = "NAME")]
    pub repo: Option<String>,
    /// Where the repo is now.
    #[arg(value_name = "PATH")]
    pub path: PathBuf,
    /// Print every change and stop.
    #[arg(long)]
    pub dry_run: bool,
    /// Move a repo with no commits and no remote, which cannot be compared.
    #[arg(long)]
    pub force: bool,
    /// Remove a symlink left at the old path without asking.
    #[arg(long)]
    pub remove_link: bool,
}

/// Run the subcommand with the parsed arguments.
pub fn run(args: Args) -> Result<()> {
    match args.command {
        Sub::Move(args) => move_repo(args),
    }
}

fn move_repo(args: MoveArgs) -> Result<()> {
    let paths = Paths::from_env();
    // An app answering on the project's socket holds its sessions.
    if answering_sockets(&paths.runtime).contains(&paths.socket(&args.id)) {
        bail!("close Dovetail first: it is open on project {}", args.id);
    }
    let registry = Db::open(&paths, None).context("opening the project registry")?;
    let project = projects::find(&registry, &args.id)?;
    drop(registry);
    let db = Db::open(&paths, Some(&project.id)).context("opening the project database")?;
    let agents = db.load_agents().wait()?;
    let plan = relocate::plan_move(
        &db,
        &paths,
        &project,
        &agents,
        args.repo.as_deref(),
        &args.path,
        args.force,
    )?;
    if args.dry_run {
        for line in plan.describe() {
            println!("{line}");
        }
        println!("dry run: nothing was changed");
        return Ok(());
    }
    let report = relocate::apply_move(&db, &paths, &plan)?;
    note(&db, &report)?;
    println!("{}", report.summary());
    if let Some(link) = &report.old_link {
        let remove = args.remove_link
            || (std::io::stdin().is_terminal()
                && ask(&format!("Remove the symlink at {}? (y/n) ", link.display()))?);
        if remove {
            relocate::remove_old_link(&db, link)?;
            println!("removed the symlink at {}", link.display());
        } else {
            println!(
                "{} is a symlink to the new folder; it was left in place",
                link.display()
            );
        }
    }
    Ok(())
}

/// The move's Activity note, in the project's history.
fn note(db: &Db, report: &MoveReport) -> Result<()> {
    let id = db.max_ids().wait()?.activity + 1;
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    db.add_activity(ActivityItem {
        id,
        at_ms,
        agent: None,
        kind: ActivityKind::Lifecycle,
        text: report.summary(),
    })
    .wait()?;
    Ok(())
}

fn ask(question: &str) -> Result<bool> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}
