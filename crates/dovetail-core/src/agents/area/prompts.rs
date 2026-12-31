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

/// The area lands its work, knowing what the review left open.
pub(super) fn land(paths: &Paths, job: &Job, review: Option<&str>, notes: &str) -> String {
    let review = review
        .map(str::trim)
        .filter(|page| !page.is_empty())
        .map_or(String::new(), |page| {
            format!("The review passed. It says:\n\n{page}\n\n")
        });
    format!(
        "{review}Job {} is ready to land.\n\n{}\n\n# Your notes as they are now\n\n{}",
        job.id.0,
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
        land(paths, job, None, notes),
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
