//! Home: the projects to open.

use serde::Serialize;

use super::Shown;
use crate::state::State;

/// Home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Home {
    /// Every project.
    pub projects: Vec<ProjectRow>,
}

/// One project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProjectRow {
    /// Its id, for `Act`.
    pub id: String,
    /// Its name.
    pub name: String,
}

/// Home for `state`.
pub fn home(state: &State, _shown: &Shown) -> Home {
    let projects = state.snap().projects.iter();
    Home {
        projects: projects
            .map(|p| ProjectRow {
                id: p.id.0.clone(),
                name: p.name.clone(),
            })
            .collect(),
    }
}
