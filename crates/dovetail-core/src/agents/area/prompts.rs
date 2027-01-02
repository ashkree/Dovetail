//! What the sessions of a job are told: its task and brief, what the stage before left, and the
//! stage's own prompt, a file the user can edit (ADR 0040).

use std::path::Path;

use dovetail_api::area::{Area, Job, OwnStage, Stage, StageResult, StageWho};
use dovetail_api::task::Task;

use crate::paths::Paths;
use crate::settings::pipeline::Pipeline;

/// Where the stages' prompts are.
#[derive(Clone, Copy)]
pub(crate) struct Prompts<'a> {
    pub(crate) paths: &'a Paths,
    pub(crate) pipeline: &'a Pipeline,
}

impl Prompts<'_> {
    /// The prompt of one of Dovetail's own stages as installed (`<config>/stages/<name>.md`, or
    /// the file the pipeline names), or as shipped.
    fn installed(self, name: &str, shipped: &str) -> String {
        let file = self.pipeline.prompt_file(name);
        let path = self.paths.stage_prompt(&file);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            // The user chose another file: what they wrote there is not left out in silence.
            Err(e) if file != format!("{name}.md") => unreadable(&path, &e),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("reading {}: {e}", path.display());
                }
                shipped.to_owned()
            }
        };
        text.trim().to_owned()
    }

    fn stage(self, stage: &Stage) -> String {
        let shipped = match stage {
            Stage::Build => include_str!("../../../../../config/stages/build.md"),
            Stage::Review => include_str!("../../../../../config/stages/review.md"),
            Stage::Land => include_str!("../../../../../config/stages/land.md"),
            Stage::Own(own) => return self.own(own),
        };
        self.installed(stage.name(), shipped)
    }

    /// A stage of the user's own: their prompt, and how it ends, which they need not write.
    fn own(self, own: &OwnStage) -> String {
        let path = self.paths.stage_prompt(&own.prompt);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| unreadable(&path, &e));
        let ends = match own.who {
            StageWho::Worker => {
                "Commit what you change on your branch and push nothing. End this stage with \
                 `coordination_finish_stage`: `pass` when it is done, with what you did in \
                 `page`; `blocked` when you cannot go on without an answer."
            }
            StageWho::Reviewer => {
                "Change nothing. End with `coordination_finish_stage`: `back` when something must \
                 be fixed, with the findings in `page`; `pass` when nothing must, with \
                 suggestions in `page`; `blocked` when only the user can settle it."
            }
        };
        format!("# Your stage: {}\n\n{}\n\n{ends}", own.name, text.trim())
    }
}

/// In place of a prompt that cannot be read: the job stops, and the user hears why.
fn unreadable(path: &Path, e: &std::io::Error) -> String {
    tracing::warn!("reading {}: {e}", path.display());
    format!(
        "What this stage is for is in `{}`, which cannot be read: {e}. Do not guess it. Tell the \
         user that; in a job, by ending the stage with `coordination_finish_stage` as `blocked`.",
        path.display()
    )
}

/// Stands in a prompt for the commit the work starts after, until its code copy is ready.
pub(super) const BASE: &str = "{base}";

/// Stands in a prompt for the folder the work is in, until it is sent: a job can get another code
/// copy before that.
pub(super) const FOLDER: &str = "{the code copy}";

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
    prompts: Prompts,
    job: &Job,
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
        place(job),
        prompts.stage(&Stage::Review),
    )
}

/// How work is planned up to the go. It is the coordinator's stage, so it stands at the end of
/// its role prompt.
pub(crate) fn shape(prompts: Prompts) -> String {
    let shipped = include_str!("../../../../../config/stages/shape.md");
    prompts.installed("shape", shipped)
}

/// How an idea is worked out with the user, away from the code.
pub(crate) fn ideate(prompts: Prompts) -> String {
    let shipped = include_str!("../../../../../config/stages/ideate.md");
    prompts.installed("ideate", shipped)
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
fn place(job: &Job) -> String {
    match &job.branch {
        Some(branch) => format!("The code is in `{FOLDER}`, on branch `{branch}`."),
        None => format!(
            "The code is in `{FOLDER}`. It has no git, so there is no branch and nothing to commit, \
             and others may work in the same folder."
        ),
    }
}

/// A stage's own prompt, for an area. `tried`: the user tries the work.
pub(super) fn work_stage(prompts: Prompts, stage: &Stage, tried: bool) -> String {
    let tried = if tried && *stage == Stage::Build {
        "\n\nThe user tries this work when it is done: end the stage with `to_try`."
    } else {
        ""
    };
    format!("{}{tried}", prompts.stage(stage))
}

/// The first message of a job that does work, with its first stage.
pub(super) fn first(
    prompts: Prompts,
    job: &Job,
    stage: &Stage,
    task: Option<&Task>,
    coordinator: &str,
    tried: bool,
) -> String {
    format!(
        "Job {} for you.\n\n{}\n\n{} The coordinator's session is named `{coordinator}`: use \
         that name when you message it.\n\n{}",
        job.id.0,
        work(job, task),
        place(job),
        work_stage(prompts, stage, tried),
    )
}

/// What a fresh reviewer gets: the plan and the commits, not what the area thinks of them.
pub(super) fn review(
    prompts: Prompts,
    job: &Job,
    stage: &Stage,
    task: Option<&Task>,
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
        place(job),
        prompts.stage(stage),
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

/// What the reviews that just passed left open, for the area that goes on.
pub(super) fn reviewed(job: &Job) -> String {
    let passed = job.passed.iter().rev();
    let mut pages: Vec<String> = passed
        .take_while(|p| p.stage.is_review() && p.result == StageResult::Pass)
        .filter(|p| !p.page.trim().is_empty())
        .map(|p| match &p.stage {
            Stage::Own(own) => format!(
                "The stage `{}` passed. It says:\n\n{}\n\n",
                own.name,
                p.page.trim()
            ),
            _ => format!("The review passed. It says:\n\n{}\n\n", p.page.trim()),
        })
        .collect();
    pages.reverse();
    pages.concat()
}

/// The area lands its work. `onto`: the branch it lands on in place of the default branch.
pub(super) fn land(prompts: Prompts, job: &Job, area: Option<&Area>, onto: Option<&str>) -> String {
    let notes = match area {
        Some(a) if a.helper => NO_NOTES.to_owned(),
        Some(a) if !a.notes.is_empty() => format!("# Your notes as they are now\n\n{}", a.notes),
        _ => "# Your notes as they are now\n\nNone yet.".to_owned(),
    };
    format!(
        "Job {} is ready to land.\n\n{}{}\n\n{notes}",
        job.id.0,
        onto.map(onto_branch).unwrap_or_default(),
        prompts.stage(&Stage::Land),
    )
}

/// The stage's prompt is for areas, which write notes at the end.
const NO_NOTES: &str = "You are a helper: leave out the step about your notes, and give no `notes` \
                        when you end the stage. What others should know goes in `page`.";

/// The user tried the work of an earlier job and it is good: this one only lands it. The area may
/// have a fresh chat, so it is told what the work is.
pub(super) fn land_good(prompts: Prompts, job: &Job, task: Option<&Task>, area: &Area) -> String {
    format!(
        "The user tried this work and it is good. It was built and reviewed before.\n\n{}\n\n{}\n\n{}",
        work(job, task),
        place(job),
        land(prompts, job, Some(area), None),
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
    if area.helper {
        return format!("# You are {}\n", area.name);
    }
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
