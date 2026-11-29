//! `dovetail worktrees migrate [--project <id>]... [--skip <id>]... [--dry-run]` (ADR 0034): moves
//! every live slice worktree made under Dovetail's data folder into its repo's `.worktrees/`.
//!
//! Without `--project` every registered project is migrated; `--skip` leaves one out. It refuses
//! while Dovetail is open on any of them (the same "close Dovetail first" rule as `upgrade`).
//! A dry run prints every step and changes nothing. The steps are `dovetail_core::code::migrate`'s.

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use dovetail_core::app::upgrade::answering_sockets;
use dovetail_core::code::migrate;
use dovetail_core::settings::paths::Paths;
use dovetail_core::storage::Db;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    pub command: WorktreesCommand,
}

#[derive(Debug, clap::Subcommand)]
pub enum WorktreesCommand {
    /// Move worktrees from Dovetail's data folder into each repo's `.worktrees/`.
    Migrate(MigrateArgs),
}

#[derive(Debug, clap::Args)]
pub struct MigrateArgs {
    /// Migrate only this project (repeatable; default: every registered project).
    #[arg(long = "project", value_name = "ID")]
    pub projects: Vec<String>,
    /// Leave this project out (repeatable).
    #[arg(long = "skip", value_name = "ID")]
    pub skip: Vec<String>,
    /// Print every step and change nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// Run the subcommand with the parsed arguments.
pub fn run(args: Args) -> Result<()> {
    match args.command {
        WorktreesCommand::Migrate(args) => run_migrate(&Paths::from_env(), &args),
    }
}

fn run_migrate(paths: &Paths, args: &MigrateArgs) -> Result<()> {
    let registry = Db::open(paths, None).context("opening the project registry")?;
    let registered: Vec<String> = registry
        .list_projects()
        .wait()
        .context("listing projects")?
        .into_iter()
        .map(|p| p.id)
        .collect();
    drop(registry);
    let known: BTreeSet<&str> = registered.iter().map(String::as_str).collect();
    for id in args.projects.iter().chain(&args.skip) {
        if !known.contains(id.as_str()) {
            bail!("no registered project {id:?}");
        }
    }
    let selected: Vec<&String> = registered
        .iter()
        .filter(|id| args.projects.is_empty() || args.projects.contains(id))
        .filter(|id| !args.skip.contains(id))
        .collect();

    let open = answering_sockets(&paths.runtime);
    let busy: Vec<&str> = selected
        .iter()
        .filter(|id| open.contains(&paths.socket(id)))
        .map(|id| id.as_str())
        .collect();
    if !busy.is_empty() {
        bail!("close Dovetail first: it is open on {}", busy.join(", "));
    }

    let mut failed = 0;
    for id in selected {
        let db = Db::open(paths, Some(id)).with_context(|| format!("opening {id}'s state"))?;
        let agents = db
            .load_agents()
            .wait()
            .with_context(|| format!("reading {id}'s agents"))?;
        let plan = migrate::plan(paths, &agents);
        if plan.moves.is_empty() && plan.skipped.is_empty() {
            println!("{id}: nothing to migrate");
            continue;
        }
        println!("{id}:");
        for skipped in &plan.skipped {
            println!(
                "  skip {} ({}): {}",
                skipped.name,
                skipped.path.display(),
                skipped.reason
            );
        }
        for mv in &plan.moves {
            println!("  {}:", mv.name);
            for step in mv.steps(id) {
                println!("    {step}");
            }
            if args.dry_run {
                continue;
            }
            match migrate::apply(paths, id, &db, mv) {
                Ok(done) => {
                    println!(
                        "    done: {} stored path(s), {} transcript(s), {} symlink(s)",
                        done.rewritten.worktrees + done.rewritten.kept,
                        done.rewritten.transcripts,
                        done.links
                    );
                    for warning in &done.warnings {
                        println!("    warning: {warning}");
                    }
                }
                Err(e) => {
                    failed += 1;
                    eprintln!("    failed: {e}");
                }
            }
        }
    }
    if args.dry_run {
        println!("dry run: nothing was changed");
    }
    if failed > 0 {
        bail!("{failed} worktree(s) could not be moved; see above");
    }
    Ok(())
}
