//! The pipeline file (ADR 0040): the sizes work can have, the stages of each, and the user's own
//! stages. `~/.config/dovetail/pipeline.toml` is for every project, and
//! `projects/<id>.pipeline.toml` replaces any part of it, by name, for one.
//!
//! ```toml
//! [pipeline]
//! small  = ["build", "land"]
//! medium = ["shape", "build", "security", "review", "land", "try"]
//! docs   = ["build", "land"]        # a size of the user's own
//!
//! [stage.security]                  # a stage of the user's own
//! who    = "reviewer"               # or "worker": the area itself
//! prompt = "security.md"            # in ~/.config/dovetail/stages/
//! ```
//!
//! There are no conditions, branches or loops: a sentence in a prompt does that. What the parts of
//! the work rest on is checked here, so the job engine can count on it: every size has `build`,
//! ends with `land`, and has `try` only next to `land` and after a plan.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use dovetail_api::area::{JobSize, OwnStage, SizeStages, Stage, StageWho};
use serde::Deserialize;
use toml::Spanned;

use crate::paths::Paths;

/// Longest name of a size or stage.
const MAX_NAME: usize = 24;

/// The sizes and prompts in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pipeline {
    /// Small, medium and large, then the user's own.
    pub sizes: Vec<SizeStages>,
    /// The prompt files of Dovetail's own stages that are not called after them.
    prompts: BTreeMap<String, String>,
}

impl Default for Pipeline {
    fn default() -> Self {
        Self {
            sizes: SizeStages::standard(),
            prompts: BTreeMap::new(),
        }
    }
}

/// Why a pipeline file cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    /// It cannot be read.
    #[error("{} could not be read: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// Something in it is wrong.
    #[error("{file}, line {line}: {why}")]
    Mistake {
        /// The file's name.
        file: String,
        /// The line, from 1.
        line: usize,
        /// What is wrong.
        why: String,
    },
}

/// One file as written.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    pipeline: BTreeMap<Spanned<String>, Spanned<Vec<Spanned<String>>>>,
    #[serde(default)]
    stage: BTreeMap<Spanned<String>, Spanned<StageTable>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StageTable {
    who: Option<Spanned<String>>,
    prompt: Option<Spanned<String>>,
}

/// A mistake at a place of a text.
struct Wrong(Range<usize>, String);

/// The two files' texts; empty where there is none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Texts {
    /// `pipeline.toml`.
    pub every: String,
    /// `projects/<id>.pipeline.toml`.
    pub project: String,
}

impl Texts {
    /// Reads the files as they are now. `project`: its id, when one is open.
    pub fn read(paths: &Paths, project: Option<&str>) -> Result<Self, PipelineError> {
        Self::of(project, |id| paths.pipeline(id))
    }

    /// The last ones that had no mistake.
    pub fn last_good(paths: &Paths, project: Option<&str>) -> Result<Self, PipelineError> {
        Self::of(project, |id| paths.last_pipeline(id))
    }

    fn of(
        project: Option<&str>,
        path: impl Fn(Option<&str>) -> PathBuf,
    ) -> Result<Self, PipelineError> {
        let every = text(&path(None))?;
        let project = project.map_or(Ok(String::new()), |id| text(&path(Some(id))))?;
        Ok(Self { every, project })
    }
}

/// A file that is not there is empty; one that cannot be read is an error.
pub(super) fn text(path: &Path) -> Result<String, PipelineError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(source) => Err(PipelineError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Dovetail's own stages, and who does each.
const FIXED: [(&str, &str); 6] = [
    ("ideate", "me"),
    ("shape", "coordinator"),
    ("build", "worker"),
    ("review", "reviewer"),
    ("land", "worker"),
    ("try", "me"),
];

/// What the files read so far come to.
struct Reading<'a> {
    pipeline: Pipeline,
    own: BTreeMap<String, OwnStage>,
    has_prompt: &'a dyn Fn(&str) -> bool,
}

impl Pipeline {
    /// Reads and checks both files. `has_prompt` says whether the `stages` folder has a file.
    pub fn read(
        texts: &Texts,
        project: Option<&str>,
        has_prompt: &dyn Fn(&str) -> bool,
    ) -> Result<Self, PipelineError> {
        let mut reading = Reading {
            pipeline: Self::default(),
            own: BTreeMap::new(),
            has_prompt,
        };
        let every = reading.parse("pipeline.toml", &texts.every)?;
        let name = format!("{}.pipeline.toml", project.unwrap_or_default());
        let one = reading.parse(&name, &texts.project)?;
        // All stages first: a size may use one that the other file changes.
        reading.stages("pipeline.toml", &texts.every, &every)?;
        reading.stages(&name, &texts.project, &one)?;
        reading.sizes("pipeline.toml", &texts.every, &every, false)?;
        reading.sizes(&name, &texts.project, &one, true)?;
        let rank = |s: &SizeStages| {
            let standard = [JobSize::SMALL, JobSize::MEDIUM, JobSize::LARGE];
            let at = standard.iter().position(|known| *known == s.size);
            (at.unwrap_or(standard.len()), s.size.clone())
        };
        reading.pipeline.sizes.sort_by_key(rank);
        Ok(reading.pipeline)
    }

    /// The size called `size`.
    pub fn size(&self, size: &JobSize) -> Option<&SizeStages> {
        self.sizes.iter().find(|s| s.size == *size)
    }

    /// The names of the sizes, for a message.
    pub fn names(&self) -> String {
        let names: Vec<&str> = self.sizes.iter().map(|s| s.size.as_str()).collect();
        names.join(", ")
    }

    /// The prompt file of one of Dovetail's own stages.
    pub fn prompt_file(&self, stage: &str) -> String {
        let named = self.prompts.get(stage).cloned();
        named.unwrap_or_else(|| format!("{stage}.md"))
    }
}

impl Reading<'_> {
    fn parse(&self, file: &str, text: &str) -> Result<File, PipelineError> {
        toml::from_str(text).map_err(|e| {
            mistake(
                file,
                text,
                Wrong(e.span().unwrap_or(0..0), e.message().into()),
            )
        })
    }

    fn stages(&mut self, name: &str, text: &str, file: &File) -> Result<(), PipelineError> {
        for (key, table) in &file.stage {
            self.stage(key, table)
                .map_err(|wrong| mistake(name, text, wrong))?;
        }
        Ok(())
    }

    fn sizes(
        &mut self,
        name: &str,
        text: &str,
        file: &File,
        by_project: bool,
    ) -> Result<(), PipelineError> {
        for (key, list) in &file.pipeline {
            let size = self
                .size(key, list, by_project)
                .map_err(|wrong| mistake(name, text, wrong))?;
            self.pipeline.sizes.retain(|s| s.size != size.size);
            self.pipeline.sizes.push(size);
        }
        Ok(())
    }

    /// Takes in one `[stage.x]`.
    fn stage(&mut self, key: &Spanned<String>, table: &Spanned<StageTable>) -> Result<(), Wrong> {
        let name = key.get_ref();
        check_name(key)?;
        let StageTable { who, prompt } = table.get_ref();
        if let Some(prompt) = prompt {
            let file = prompt.get_ref();
            let plain = file.ends_with(".md") && !file.contains(['/', '\\']) && *file != ".md";
            if !plain {
                return Err(Wrong(
                    prompt.span(),
                    format!("`{file}` is not the name of a prompt file, such as \"security.md\""),
                ));
            }
            if !(self.has_prompt)(file) {
                return Err(Wrong(
                    prompt.span(),
                    format!("there is no `{file}` in the `stages` folder"),
                ));
            }
        }
        if let Some((_, does)) = FIXED.iter().find(|(fixed, _)| fixed == name) {
            if let Some(who) = who.as_ref().filter(|who| who.get_ref() != does) {
                return Err(Wrong(
                    who.span(),
                    format!("`{name}` is always done by \"{does}\""),
                ));
            }
            match prompt {
                Some(prompt) if name == "try" => {
                    return Err(Wrong(
                        prompt.span(),
                        "`try` is yours: it has no prompt".into(),
                    ));
                }
                Some(prompt) => {
                    let file = prompt.get_ref().clone();
                    self.pipeline.prompts.insert(name.clone(), file);
                }
                None => {}
            }
            return Ok(());
        }
        let Some(who) = who else {
            return Err(Wrong(
                key.span(),
                format!("`{name}` needs `who`: \"worker\" or \"reviewer\""),
            ));
        };
        let does = match who.get_ref().as_str() {
            "worker" => StageWho::Worker,
            "reviewer" => StageWho::Reviewer,
            other => {
                return Err(Wrong(
                    who.span(),
                    format!(
                        "a stage of your own is done by \"worker\" or \"reviewer\", not \"{other}\""
                    ),
                ));
            }
        };
        let Some(prompt) = prompt else {
            return Err(Wrong(
                key.span(),
                format!("`{name}` needs `prompt`: a file in the `stages` folder"),
            ));
        };
        self.own.insert(
            name.clone(),
            OwnStage {
                name: name.clone(),
                who: does,
                prompt: prompt.get_ref().clone(),
            },
        );
        Ok(())
    }

    /// Checks one size and its stages.
    fn size(
        &self,
        key: &Spanned<String>,
        list: &Spanned<Vec<Spanned<String>>>,
        by_project: bool,
    ) -> Result<SizeStages, Wrong> {
        check_name(key)?;
        let names = list.get_ref();
        let at = |name: &str| names.iter().position(|n| n.get_ref() == name);
        let missing = |why: String| Err(Wrong(list.span(), why));
        let size = JobSize::named(key.get_ref().clone());
        let mut stages = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let known = name.get_ref().as_str();
            let wrong = |why: String| Err(Wrong(name.span(), why));
            if at(known) != Some(i) {
                return wrong(format!("`{known}` is in the list twice"));
            }
            match known {
                "shape" if i > 0 => return wrong("`shape` comes first".into()),
                "shape" | "try" => {}
                "build" => stages.push(Stage::Build),
                "review" => stages.push(Stage::Review),
                "land" => stages.push(Stage::Land),
                "ideate" => {
                    return wrong(
                        "an idea comes before work has a size: start one in the window".into(),
                    );
                }
                _ => match self.own.get(known) {
                    Some(own) => stages.push(Stage::Own(own.clone())),
                    None => {
                        return wrong(format!("there is no stage `{known}`: add [stage.{known}]"));
                    }
                },
            }
            if stages.last().is_some_and(Stage::is_review) && !stages.contains(&Stage::Build) {
                return wrong(format!(
                    "`{known}` comes before `build`: there is nothing to check yet"
                ));
            }
        }
        for needed in ["build", "land"] {
            if at(needed).is_none() {
                return missing(format!("`{size}` needs `{needed}`"));
            }
        }
        if stages.last() != Some(&Stage::Land) {
            return missing("`land` is the last stage: only `try` can come after it".into());
        }
        let planned = at("shape").is_some();
        let tried = at("try");
        let land = at("land").unwrap_or_default();
        if let Some(i) = tried {
            if i.abs_diff(land) != 1 {
                return Err(Wrong(
                    names[i].span(),
                    "`try` goes right before `land` or right after it".into(),
                ));
            }
            if !planned {
                return Err(Wrong(
                    names[i].span(),
                    "`try` needs `shape`: only planned work waits for you to try it".into(),
                ));
            }
        }
        if size == JobSize::LARGE && (!planned || tried.is_none()) {
            return missing(
                "`large` needs `shape` and `try`: its jobs are planned and tried together".into(),
            );
        }
        Ok(SizeStages {
            size,
            stages,
            planned,
            tried: tried.is_some(),
            try_first: tried.filter(|_| by_project).map(|i| i < land),
        })
    }
}

fn check_name(name: &Spanned<String>) -> Result<(), Wrong> {
    let text = name.get_ref();
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    let good = text.bytes().all(plain)
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text.len() <= MAX_NAME;
    if good {
        return Ok(());
    }
    Err(Wrong(
        name.span(),
        format!(
            "`{text}` is no name: use small letters, digits and `-`, at most {MAX_NAME} of them, \
             a letter first"
        ),
    ))
}

fn mistake(file: &str, text: &str, Wrong(at, why): Wrong) -> PipelineError {
    let before = text.get(..at.start).unwrap_or(text);
    PipelineError::Mistake {
        file: file.to_owned(),
        line: 1 + before.matches('\n').count(),
        why,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(every: &str, project: &str) -> Result<Pipeline, PipelineError> {
        let texts = Texts {
            every: every.into(),
            project: project.into(),
        };
        Pipeline::read(&texts, Some("shop"), &|file| file != "gone.md")
    }

    fn names(p: &Pipeline, size: &str) -> Vec<String> {
        p.size(&JobSize::named(size)).unwrap().names(false)
    }

    /// The installed file says what holds without one, and shows the example it is explained by.
    #[test]
    fn the_shipped_file_is_the_default() {
        let shipped = include_str!("../../../../config/pipeline.toml");
        assert_eq!(read(shipped, "").unwrap(), Pipeline::default());
        assert_eq!(read("", "").unwrap(), Pipeline::default());
    }

    #[test]
    fn a_project_replaces_parts_by_name() {
        let p = read(
            "[pipeline]\n\
             medium = [\"shape\", \"build\", \"safety\", \"review\", \"land\", \"try\"]\n\
             docs = [\"build\", \"land\"]\n\
             [stage.safety]\nwho = \"reviewer\"\nprompt = \"safety.md\"\n\
             [stage.land]\nprompt = \"mine.md\"\n",
            "[pipeline]\nlarge = [\"shape\", \"build\", \"review\", \"try\", \"land\"]\n\
             [stage.safety]\nwho = \"worker\"\nprompt = \"other.md\"\n",
        )
        .unwrap();
        assert_eq!(p.names(), "small, medium, large, docs");
        let medium = p.size(&JobSize::MEDIUM).unwrap();
        assert_eq!(
            medium.names(false),
            ["shape", "build", "safety", "review", "land", "try"]
        );
        let Stage::Own(own) = &medium.stages[1] else {
            panic!("{medium:?}");
        };
        assert_eq!(
            (own.who, own.prompt.as_str()),
            (StageWho::Worker, "other.md")
        );
        // Only the project's own file places "try" by hand.
        assert_eq!(medium.try_first, None);
        assert_eq!(p.size(&JobSize::LARGE).unwrap().try_first, Some(true));
        assert_eq!(names(&p, "docs"), ["build", "land"]);
        assert_eq!(names(&p, "small"), ["build", "land"]);
        assert_eq!(p.prompt_file("land"), "mine.md");
        assert_eq!(p.prompt_file("build"), "build.md");
    }

    #[test]
    fn a_mistake_names_its_file_and_line() {
        let project = |text: &str| read("", text).unwrap_err().to_string();
        let size = |list: &str| project(&format!("# mine\n[pipeline]\nmine = [{list}]\n"));
        for (list, why) in [
            (r#""build""#, "`mine` needs `land`"),
            (r#""land""#, "`mine` needs `build`"),
            (
                r#""build", "build", "land""#,
                "`build` is in the list twice",
            ),
            (r#""build", "shape", "land""#, "`shape` comes first"),
            (r#""review", "build", "land""#, "nothing to check yet"),
            (r#""build", "land", "review""#, "`land` is the last stage"),
            (r#""build", "land", "try""#, "`try` needs `shape`"),
            (
                r#""shape", "build", "try", "review", "land""#,
                "right before `land`",
            ),
            (r#""build", "docs", "land""#, "add [stage.docs]"),
            (r#""ideate", "build", "land""#, "an idea comes before"),
        ] {
            let said = size(list);
            assert!(said.starts_with("shop.pipeline.toml, line 3: "), "{said}");
            assert!(said.contains(why), "{said}");
        }
        let large = project("[pipeline]\nlarge = [\"build\", \"land\"]\n");
        assert!(large.contains("line 2: `large` needs `shape` and `try`"));
        for (text, why) in [
            ("[pipeline]\nMine = []\n", "line 2: `Mine` is no name"),
            ("[pipeline\n", "line 1: "),
            ("[stage.a]\nprompt = \"a.md\"\n", "line 1: `a` needs `who`"),
            (
                "[stage.a]\nwho = \"worker\"\n",
                "line 1: `a` needs `prompt`",
            ),
            (
                "[stage.a]\nwho = \"me\"\nprompt = \"a.md\"\n",
                "line 2: a stage of your own",
            ),
            (
                "[stage.review]\nwho = \"worker\"\n",
                "line 2: `review` is always done by",
            ),
            ("[stage.try]\nprompt = \"a.md\"\n", "line 2: `try` is yours"),
            (
                "[stage.build]\nprompt = \"gone.md\"\n",
                "line 2: there is no `gone.md`",
            ),
            (
                "[stage.build]\nprompt = \"../a.md\"\n",
                "line 2: `../a.md` is not",
            ),
            (
                "[stage.build]\nneeds = \"my go\"\n",
                "line 2: unknown field `needs`",
            ),
            (
                "\nto_try_limit = 3\n",
                "line 2: unknown field `to_try_limit`",
            ),
        ] {
            let said = project(text);
            assert!(said.contains(why), "{said}");
        }
        // The file for every project says which one it is.
        let every = read("[pipeline]\nmedium = 3\n", "")
            .unwrap_err()
            .to_string();
        assert!(every.starts_with("pipeline.toml, line 2: "), "{every}");
    }
}
