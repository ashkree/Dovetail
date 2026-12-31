//! The stages work goes through, and the sizes that name them (ADR 0040). The user can have
//! their own, in `pipeline.toml`.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// A stage of a job. Work under way keeps the ones it was given, whatever the file says later.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The area does the work.
    Build,
    /// A fresh session that cannot change files checks it.
    Review,
    /// The area lands it and writes its notes.
    Land,
    /// One of the user's own.
    Own(OwnStage),
}

/// A stage the user added.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OwnStage {
    /// Its name in the file.
    pub name: String,
    /// Who does it.
    pub who: StageWho,
    /// Its prompt file, in the `stages` folder.
    pub prompt: String,
}

/// Who does one of the user's own stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageWho {
    /// The area, in its chat.
    Worker,
    /// A fresh session that cannot change files.
    Reviewer,
}

impl Stage {
    /// Its name in the file.
    pub fn name(&self) -> &str {
        match self {
            Stage::Build => "build",
            Stage::Review => "review",
            Stage::Land => "land",
            Stage::Own(own) => &own.name,
        }
    }

    /// Whether a fresh reviewer does it, while the area is off.
    pub fn is_review(&self) -> bool {
        match self {
            Stage::Review => true,
            Stage::Own(own) => own.who == StageWho::Reviewer,
            Stage::Build | Stage::Land => false,
        }
    }

    /// Its name as the user reads it: `security-check` is "Security check".
    pub fn title(&self) -> String {
        let name = self.name().replace('-', " ");
        let mut letters = name.chars();
        letters.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(letters).collect()
        })
    }
}

/// How big work is, by name: it decides the stages.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobSize(Cow<'static, str>);

impl JobSize {
    /// A clear job with no open choices.
    pub const SMALL: JobSize = JobSize(Cow::Borrowed("small"));
    /// Every other work of one job.
    pub const MEDIUM: JobSize = JobSize(Cow::Borrowed("medium"));
    /// Work of several jobs, and only that.
    pub const LARGE: JobSize = JobSize(Cow::Borrowed("large"));

    /// The size called `name`.
    pub fn named(name: impl Into<String>) -> Self {
        Self(Cow::Owned(name.into()))
    }

    /// Its name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for JobSize {
    fn default() -> Self {
        Self::MEDIUM
    }
}

impl std::fmt::Display for JobSize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What work of one size goes through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeStages {
    /// The size.
    pub size: JobSize,
    /// The stages of each of its jobs. `Build` is among them, and `Land` is the last one.
    pub stages: Vec<Stage>,
    /// It starts with a plan and the user's go.
    pub planned: bool,
    /// The user tries it before it is finished.
    pub tried: bool,
    /// Whether they try it before it lands, when the project's own file says so. Left out, that
    /// follows how the project lands its work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub try_first: Option<bool>,
}

impl SizeStages {
    /// The sizes there are without a file: small, medium and large.
    pub fn standard() -> Vec<SizeStages> {
        let reviewed = || vec![Stage::Build, Stage::Review, Stage::Land];
        [
            (JobSize::SMALL, vec![Stage::Build, Stage::Land]),
            (JobSize::MEDIUM, reviewed()),
            (JobSize::LARGE, reviewed()),
        ]
        .into_iter()
        .map(|(size, stages)| {
            let small = size == JobSize::SMALL;
            SizeStages {
                size,
                stages,
                planned: !small,
                tried: !small,
                try_first: None,
            }
        })
        .collect()
    }

    /// Every stage by name, from the plan to "good", with `try` where this size has it.
    /// `try_first`: that is before landing.
    pub fn names(&self, try_first: bool) -> Vec<String> {
        let mut names = Vec::new();
        if self.planned {
            names.push("shape".to_owned());
        }
        names.extend(stage_names(&self.stages, self.tried, try_first));
        names
    }
}

/// `stages` by name, with `try` in its place when the user tries the work.
pub fn stage_names(stages: &[Stage], tried: bool, try_first: bool) -> Vec<String> {
    let mut names: Vec<String> = stages.iter().map(|s| s.name().to_owned()).collect();
    if tried {
        let at = names.len() - usize::from(try_first && stages.last() == Some(&Stage::Land));
        names.insert(at, "try".into());
    }
    names
}
