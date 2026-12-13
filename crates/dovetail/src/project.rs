//! `dovetail project …`: changing a registered project from the shell (ADR 0033).
//!
//! `dovetail project move <id> [--repo <name>] <path>` re-points a repo the user moved: the same
//! checks and changes as `:project move` in the app (`dovetail_core::relocate`). It refuses while
//! Dovetail is open on the project, since the app holds the sessions it would change. Its
//! `--dry-run` plans against copies of the databases, so nothing is opened for writing.
//!
//! `dovetail project merge <from> <into> [--drop-repos]` folds one project into another, and
//! `dovetail project rename-id <id> <new> [--name <name>]` changes a project's id (ADR 0033
//! points 4–6): `dovetail_core::merge_project` and `dovetail_core::rename_id`. Both are CLI only
//! and refuse while Dovetail is open on either project. `--dry-run` prints every step.
//!
//! `dovetail project set-dir <id> <path>` (or `--clear`) sets a project's working directory
//! (`dovetail_core::working_dir`), and `dovetail project rename-repo <id> <old> <new>` renames
//! one of its repos (`dovetail_core::rename_repo`); both with Dovetail closed on the project.
//!
//! `dovetail project add-repo <id> <path> [--name <name>]` adds the git repo holding `path` to a
//! project (`dovetail_core::add_repo`), with Dovetail closed on the project.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use dovetail_core::settings::paths::Paths;
use dovetail_core::storage::{Db, Scratch};
use dovetail_core::tracking::projects;
use dovetail_core::{
    add_repo, merge_project, project_ops, relocate, rename_id, rename_repo, working_dir,
};

/// Subcommand names reserved under `dovetail project`: a project whose id matches one of these
/// must be opened via `dovetail project open <id>`.
pub const RESERVED_SUBCOMMANDS: &[&str] = &[
    "open",
    "move",
    "merge",
    "rename-id",
    "set-dir",
    "rename-repo",
    "add-repo",
    "help",
];

#[derive(Debug, clap::Args)]
#[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
pub struct Args {
    #[command(subcommand)]
    pub command: Option<Sub>,

    /// Open a registered project by id (research projects too).
    #[arg(value_name = "ID", required = true)]
    pub id: Option<String>,

    /// Forwarded initial prompt to auto-send to the coordinator once opened (internal).
    #[arg(long, hide = true, value_name = "PROMPT")]
    pub initial_prompt: Option<String>,
}

impl Args {
    /// If this invocation opens a project (`dovetail project <id>` or `dovetail project open <id>`),
    /// returns `(id, initial_prompt)`.
    pub fn open_target(&self) -> Option<(&str, Option<&str>)> {
        match (&self.command, &self.id) {
            (Some(Sub::Open(open)), _) => Some((&open.id, open.initial_prompt.as_deref())),
            (None, Some(id)) => Some((id.as_str(), self.initial_prompt.as_deref())),
            _ => None,
        }
    }
}

#[derive(Debug, clap::Args)]
pub struct OpenArgs {
    /// The project's id (use `dovetail project open <id>` when `<id>` matches a subcommand name).
    #[arg(value_name = "ID")]
    pub id: String,

    /// Forwarded initial prompt to auto-send to the coordinator once opened (internal).
    #[arg(long, hide = true, value_name = "PROMPT")]
    pub initial_prompt: Option<String>,
}

#[derive(Debug, clap::Subcommand)]
pub enum Sub {
    /// Open a registered project by id (fallback when the id matches a subcommand name).
    Open(OpenArgs),
    /// Re-point a repo you moved to its new folder (Dovetail never moves folders itself).
    Move(MoveArgs),
    /// Fold project FROM into project INTO, which keeps its numbers; FROM then no longer exists.
    Merge(MergeArgs),
    /// Change a project's id (its data folder, recipe and setup state follow).
    RenameId(RenameIdArgs),
    /// Set (or with --clear, unset) a project's working directory.
    SetDir(SetDirArgs),
    /// Rename one of a project's repos.
    RenameRepo(RenameRepoArgs),
    /// Add the git repo holding PATH to a project.
    AddRepo(AddRepoArgs),
}

#[derive(Debug, clap::Args)]
pub struct AddRepoArgs {
    /// The project's id.
    #[arg(value_name = "ID")]
    pub id: String,
    /// A folder inside the repo (its own top level is registered, so a repo nested in another
    /// folder is added by itself).
    #[arg(value_name = "PATH")]
    pub path: PathBuf,
    /// What agents call it; by default the slug of its folder's name.
    #[arg(long)]
    pub name: Option<String>,
    /// Print every change and stop.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, clap::Args)]
pub struct SetDirArgs {
    /// The project's id.
    #[arg(value_name = "ID")]
    pub id: String,
    /// The folder (created when missing).
    #[arg(
        value_name = "PATH",
        required_unless_present = "clear",
        conflicts_with = "clear"
    )]
    pub path: Option<PathBuf>,
    /// Unset the working directory: the coordinator goes back to the data folder.
    #[arg(long)]
    pub clear: bool,
    /// Print every change and stop.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, clap::Args)]
pub struct RenameRepoArgs {
    /// The project's id.
    #[arg(value_name = "ID")]
    pub id: String,
    /// The repo's name now.
    #[arg(value_name = "OLD")]
    pub old: String,
    /// Its new name.
    #[arg(value_name = "NEW")]
    pub new: String,
    /// Print every change and stop.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, clap::Args)]
pub struct MergeArgs {
    /// The project merged in (deleted afterwards).
    #[arg(value_name = "FROM")]
    pub from: String,
    /// The project it is merged into.
    #[arg(value_name = "INTO")]
    pub into: String,
    /// Detach FROM's repos instead of moving them to INTO (their folders are not touched).
    #[arg(long)]
    pub drop_repos: bool,
    /// Print every change and stop.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Debug, clap::Args)]
pub struct RenameIdArgs {
    /// The project's id.
    #[arg(value_name = "ID")]
    pub id: String,
    /// Its new id.
    #[arg(value_name = "NEW_ID")]
    pub new_id: String,
    /// Its new display name.
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Print every change and stop.
    #[arg(long)]
    pub dry_run: bool,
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

/// Run a non-open `dovetail project` subcommand.
pub fn run(command: Sub) -> Result<()> {
    match command {
        Sub::Open(_) => unreachable!("`dovetail project open` is dispatched to the TUI in main"),
        Sub::Move(args) => move_repo(args),
        Sub::Merge(args) => merge(&Paths::from_env(), &args),
        Sub::RenameId(args) => rename_id(&Paths::from_env(), &args),
        Sub::SetDir(args) => set_dir(&Paths::from_env(), &args),
        Sub::RenameRepo(args) => rename_repo(&Paths::from_env(), &args),
        Sub::AddRepo(args) => add_repo(&Paths::from_env(), &args),
    }
}

/// The shape the four planned operations share: print the plan, stop on `--dry-run`, else apply
/// it and print what was done.
fn plan_then_apply<P, D, E>(
    plan: Result<P, E>,
    describe: impl Fn(&P) -> Vec<String>,
    dry_run: bool,
    apply: impl FnOnce(&P) -> Result<D, E>,
    summary: impl FnOnce(&D, &P) -> Vec<String>,
) -> Result<()>
where
    E: std::error::Error + Send + Sync + 'static,
{
    let plan = plan?;
    for line in describe(&plan) {
        println!("{line}");
    }
    if dry_run {
        println!("dry run: nothing was changed");
        return Ok(());
    }
    let done = apply(&plan)?;
    println!();
    for line in summary(&done, &plan) {
        println!("{line}");
    }
    Ok(())
}

fn set_dir(paths: &Paths, args: &SetDirArgs) -> Result<()> {
    plan_then_apply(
        working_dir::plan_working_dir(paths, &args.id, args.path.as_deref()),
        working_dir::WorkingDirPlan::describe,
        args.dry_run,
        |plan| working_dir::apply_working_dir(paths, plan),
        |done, _| done.summary(),
    )
}

fn rename_repo(paths: &Paths, args: &RenameRepoArgs) -> Result<()> {
    plan_then_apply(
        rename_repo::plan_rename_repo(paths, &args.id, &args.old, &args.new),
        rename_repo::RepoRenamePlan::describe,
        args.dry_run,
        |plan| rename_repo::apply_rename_repo(paths, plan),
        rename_repo::RepoRenameDone::summary,
    )
}

fn add_repo(paths: &Paths, args: &AddRepoArgs) -> Result<()> {
    plan_then_apply(
        add_repo::plan_add_repo(paths, &args.id, &args.path, args.name.as_deref()),
        add_repo::AddRepoPlan::describe,
        args.dry_run,
        |plan| add_repo::apply_add_repo(paths, plan),
        add_repo::AddRepoDone::summary,
    )
}

fn merge(paths: &Paths, args: &MergeArgs) -> Result<()> {
    plan_then_apply(
        merge_project::plan_merge(paths, &args.from, &args.into, args.drop_repos),
        merge_project::MergePlan::describe,
        args.dry_run,
        |plan| merge_project::apply_merge(paths, plan),
        merge_project::MergeDone::summary,
    )
}

fn rename_id(paths: &Paths, args: &RenameIdArgs) -> Result<()> {
    plan_then_apply(
        rename_id::plan_rename(paths, &args.id, &args.new_id, args.name.as_deref()),
        rename_id::RenamePlan::describe,
        args.dry_run,
        |plan| rename_id::apply_rename(paths, plan),
        rename_id::RenameDone::summary,
    )
}

fn move_repo(args: MoveArgs) -> Result<()> {
    let paths = Paths::from_env();
    // An app answering on the project's socket holds its sessions.
    project_ops::refuse_open(&paths, &[&args.id])?;
    // A dry run reads copies: opening the real databases may create or migrate them.
    let scratch = if args.dry_run {
        Some(Scratch::copy(&paths, &[&args.id]).context("copying the databases")?)
    } else {
        None
    };
    let db_paths = scratch.as_ref().map_or(&paths, Scratch::paths);
    let registry = Db::open(db_paths, None).context("opening the project registry")?;
    let project = projects::find(&registry, &args.id)?;
    drop(registry);
    let db = Db::open(db_paths, Some(&project.id)).context("opening the project database")?;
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
    let report = relocate::apply_move(&db, &paths, &plan, &Default::default())?;
    relocate::record(&db, &report)?;
    println!("{}", report.summary());
    if let Some(link) = &report.old_link {
        let remove = args.remove_link
            || (std::io::stdin().is_terminal()
                && ask(&format!("Remove the symlink at {}? (y/n) ", link.display()))?);
        if remove {
            relocate::remove_old_link(link, &report.to)?;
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

fn ask(question: &str) -> Result<bool> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}
