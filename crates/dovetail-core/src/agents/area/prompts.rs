//! What the sessions of a job are told: its task and brief, what the stage before left, and the
//! stage's own prompt, a file the user can edit (ADR 0040).

use std::path::Path;

use dovetail_api::area::{Area, Job, Stage};
use dovetail_api::task::Task;

use crate::paths::Paths;

/// A stage's prompt as installed (`<config>/stages/<name>.md`), or as shipped.
fn installed(paths: &Paths, name: &str, shipped: &str) -> String {
    let path = paths.stage_prompt(name);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("reading {}: {e}", path.display());
            }
            shipped.to_owned()
        }
    };
    text.trim().to_owned()
}

/// Stands in a prompt for the commit the work starts after, until its code copy is ready.
pub(super) const BASE: &str = "{base}";

/// What a job is told whose code is in another copy than before.
pub(super) fn moved(folder: &Path, branch: &str, text: &str) -> String {
    format!(
        "Another job got your code copy while you waited. Your work is now in `{}`, on branch \
         `{branch}`: work only there. Nothing you built before is in it, only what was \
         committed.\n\n{text}",
        folder.display()
    )
}

/// A part of a large build, for the review of the whole.
pub(super) struct Part {
    pub(super) job: Job,
    pub(super) title: String,
    /// The commit its work started after.
    pub(super) base: Option<String>,
    pub(super) commit: Option<String>,
}

/// A fresh reviewer gets the whole plan and all that was built for it.
pub(super) fn review_whole(
    paths: &Paths,
    job: &Job,
    folder: &Path,
    plan: &str,
    parts: &[Part],
    onto: Option<&str>,
) -> String {
    let list: Vec<String> = parts
        .iter()
        .map(|part| {
            let commits = match (&part.base, &part.commit) {
                (Some(base), Some(commit)) => format!(" (`git log {base}..{commit}`)"),
                _ => String::new(),
            };
            let said = part.job.passed.iter().rev().map(|p| p.page.trim());
            let said = said.into_iter().find(|page| !page.is_empty());
            format!(
                "## Task #{}: {}{commits}\n\n{}\n\n{}",
                part.job.task.0,
                part.title,
                part.job.summary,
                said.unwrap_or_default()
            )
        })
        .collect();
    let commits = match onto {
        Some(_) => format!(
            " All its commits: `git log {BASE}..HEAD`, `git diff {BASE}...HEAD`. Nothing of it is \
             on the default branch yet."
        ),
        None if job.branch.is_some() => " The work has landed on the default branch. The \
                                         commits of a job may have work of others between them."
            .into(),
        None => String::new(),
    };
    format!(
        "Review job {}: a whole build. Each of its jobs was reviewed by itself. Look now at all \
         of it together: do the pieces fit, and is anything of the plan missing? Do not review \
         each job again.\n\n# The plan\n\n{}\n\n# What was built\n\n{}\n\n# Where\n\n{}{commits}\n\n{}",
        job.id.0,
        plan.trim(),
        list.join("\n\n"),
        place(job, folder),
        stage(paths, Stage::Review),
    )
}

fn stage(paths: &Paths, stage: Stage) -> String {
    let shipped = match stage {
        Stage::Build => include_str!("../../../../../config/stages/build.md"),
        Stage::Review => include_str!("../../../../../config/stages/review.md"),
        Stage::Land => include_str!("../../../../../config/stages/land.md"),
    };
    installed(paths, stage.as_str(), shipped)
}

/// How work is planned up to the go. It is the coordinator's stage, so it stands at the end of
/// its role prompt.
pub(crate) fn shape(paths: &Paths) -> String {
    let shipped = include_str!("../../../../../config/stages/shape.md");
    installed(paths, "shape", shipped)
}

/// The task and the brief: what both the area and the reviewer work from.
fn work(job: &Job, task: Option<&Task>) -> String {
    let mut out = String::new();
    if let Some(task) = task {
        out.push_str(&format!("Task #{}: {}\n\n", task.id.0, task.title));
        if !task.notes.trim().is_empty() {
            out.push_str(&format!("{}\n\n", task.notes.trim()));
        }
    }
    out.push_str(&format!("Brief:\n\n{}", job.brief.trim()));
    out
}

/// Where the work is: the copy and its branch, or the shared folder.
fn place(job: &Job, folder: &Path) -> String {
    match &job.branch {
        Some(branch) => format!(
            "The code is in `{}`, on branch `{branch}`.",
            folder.display()
        ),
        None => format!(
            "The code is in `{}`. It has no git, so there is no branch and nothing to commit, \
             and others may work in the same folder.",
            folder.display()
        ),
    }
}

/// The first message of a job.
pub(super) fn build(
    paths: &Paths,
    job: &Job,
    task: Option<&Task>,
    folder: &Path,
    coordinator: &str,
    tried: bool,
) -> String {
    let tried = if tried {
        "\n\nThe user tries this work when it is done: end the stage with `to_try`."
    } else {
        ""
    };
    format!(
        "Job {} for you.\n\n{}\n\n{} The coordinator's session is named `{coordinator}`: use \
         that name when you message it.\n\n{}{tried}",
        job.id.0,
        work(job, task),
        place(job, folder),
        stage(paths, Stage::Build),
    )
}

/// What a fresh reviewer gets: the plan and the commits, not what the area thinks of them.
pub(super) fn review(
    paths: &Paths,
    job: &Job,
    task: Option<&Task>,
    folder: &Path,
    base: Option<&str>,
    earlier: Option<&str>,
) -> String {
    let commits = base.map_or(String::new(), |base| {
        format!(" The commits to check: `git log {base}..HEAD`, `git diff {base}...HEAD`.")
    });
    let earlier = earlier.map_or(String::new(), |page| {
        format!(
            "\n\nThe review before this one sent it back with these findings. Check that each \
             is fixed:\n\n{}",
            page.trim()
        )
    });
    format!(
        "Review job {}.\n\n{}\n\n{}{commits}{earlier}\n\n{}",
        job.id.0,
        work(job, task),
        place(job, folder),
        stage(paths, Stage::Review),
    )
}

/// How a job lands on its build's own branch.
fn onto_branch(onto: &str) -> String {
    format!(
        "This job lands on its build's own branch, `{onto}`, not on the default branch. In place \
         of step 1 below, and without a landing skill:\n\n\
         - Commit everything, then `git rebase {onto}`. Settle conflicts, and run the light \
         checks again if other work came in.\n\
         - `git push . HEAD:{onto}`. If it is refused, another job landed meanwhile: rebase \
         again. Never force it.\n\
         - Push nothing to a remote and open no pull request: the user tries the whole build \
         first.\n\n"
    )
}

/// The area lands its work, knowing what the review left open. `onto`: the branch it lands on in
/// place of the default branch.
pub(super) fn land(
    paths: &Paths,
    job: &Job,
    review: Option<&str>,
    notes: &str,
    onto: Option<&str>,
) -> String {
    let review = review
        .map(str::trim)
        .filter(|page| !page.is_empty())
        .map_or(String::new(), |page| {
            format!("The review passed. It says:\n\n{page}\n\n")
        });
    format!(
        "{review}Job {} is ready to land.\n\n{}{}\n\n# Your notes as they are now\n\n{}",
        job.id.0,
        onto.map(onto_branch).unwrap_or_default(),
        stage(paths, Stage::Land),
        if notes.is_empty() { "None yet." } else { notes },
    )
}

/// The user tried the work of an earlier job and it is good: this one only lands it. The area may
/// have a fresh chat, so it is told what the work is.
pub(super) fn land_good(
    paths: &Paths,
    job: &Job,
    task: Option<&Task>,
    folder: &Path,
    notes: &str,
) -> String {
    format!(
        "The user tried this work and it is good. It was built and reviewed before.\n\n{}\n\n{}\n\n{}",
        work(job, task),
        place(job, folder),
        land(paths, job, None, notes, None),
    )
}

/// The notes were changed by somebody else while the area lands its work.
pub(super) fn new_notes(notes: &str) -> String {
    format!(
        "Your notes were changed just now, by the user or the coordinator. Start from these when \
         you rewrite them at the end of the job:\n\n{}",
        if notes.is_empty() { "(empty)" } else { notes },
    )
}

/// The area fixes what the review found.
pub(super) fn fix(job: &Job, why: &str, page: &str) -> String {
    format!(
        "The review sent job {} back: {}\n\n{}\n\nFix what holds up, commit it, and end your \
         stage again with `coordination_finish_stage`. In `page`, say what you did about each \
         finding, and why where you left one.",
        job.id.0,
        why.trim(),
        page.trim()
    )
}

/// Added to an area's role prompt: what it looks after, and its notes.
pub(super) fn about(area: &Area) -> String {
    let paths: Vec<String> = area
        .paths
        .iter()
        .map(|p| match &p.repo {
            Some(repo) => format!("- `{}` in {repo}", p.path),
            None => format!("- `{}`", p.path),
        })
        .collect();
    let notes = area.notes.trim();
    format!(
        "# Your area: {}\n\nYou look after:\n\n{}\n\n## Your notes\n\n{}\n",
        area.name,
        if paths.is_empty() {
            "- no paths yet".to_owned()
        } else {
            paths.join("\n")
        },
        if notes.is_empty() {
            "None yet. You write them at the end of a job."
        } else {
            notes
        }
    )
}
