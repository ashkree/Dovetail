//! Home: the projects to open, and what waits for the user in them. The greeter's chat is an
//! ordinary [`chat`](super::chat).

use dovetail_api::project::{ProjectKind, ProjectSummary};
use dovetail_api::tangent::TANGENTS_PROJECT;
use serde::Serialize;

use super::Shown;
use crate::state::State;

/// The most waiting things that Home lists.
const MOST: usize = 5;

/// Home. The finder uses its projects too, so it is there whatever is open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Home {
    /// Home is open, not a project.
    pub open: bool,
    /// Every project, the last one used first.
    pub projects: Vec<ProjectRow>,
    /// What waits for the user in any of them.
    pub waits: Vec<Waiting>,
}

/// One project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProjectRow {
    /// Its id, for `Act`.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Where it is, or what it is for.
    pub place: String,
    /// How many things in it wait for the user.
    pub waits: u32,
}

/// One thing that waits for the user in a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Waiting {
    /// The project's id.
    pub project: String,
    /// The project's name.
    pub name: String,
    /// What it is, in one line.
    pub what: String,
}

/// Home for `state`.
pub fn home(state: &State, _shown: &Shown) -> Home {
    let snap = state.snap();
    // Tangents is where side questions are kept. The window does not have them yet.
    let projects = snap.projects.iter().filter(|p| p.id.0 != TANGENTS_PROJECT);
    let waits = snap.cross_project_needs_you.iter().take(MOST);
    Home {
        open: snap.started_at_home,
        projects: projects
            .map(|p| ProjectRow {
                id: p.id.0.clone(),
                name: p.name.clone(),
                place: place(p),
                waits: p.counts.needs_you,
            })
            .collect(),
        waits: waits
            .map(|w| Waiting {
                project: w.project_id.0.clone(),
                name: w.project_name.clone(),
                what: w.summary.clone(),
            })
            .collect(),
    }
}

fn place(project: &ProjectSummary) -> String {
    match &project.working_dir {
        Some(dir) => short(&dir.display().to_string()),
        None if project.kind == ProjectKind::Research => "Research".into(),
        None => short(&project.repo_path.display().to_string()),
    }
}

/// `path` with `~` for the home folder.
pub fn short(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => path.to_owned(),
    }
}
