//! Builds (ADR 0040): what a plan's request adds to a request, the page of work that the user
//! tries, and its row in the sidebar.

use dovetail_api::Snapshot;
use dovetail_api::area::{Job, JobSize, JobState, Stage, StageResult};
use dovetail_api::effort::{Build, BuildId, BuildStage, Effort, EffortStatus, TryState};
use dovetail_api::inbox::{InboxKind, PLAN_PERMISSION};
use dovetail_api::task::TaskId;
use serde::Serialize;

use super::board::{self, Offer};
use super::{page, side};
use crate::act::Act;
use crate::direct::Direct;
use crate::format::{self, visible};

/// Work that waits for the user, or for its pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Trial {
    /// The build's id, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Its task's title.
    pub title: String,
    /// What to open and what to look for, or what it waits for.
    pub note: String,
    /// It waits for the user.
    pub waits: bool,
}

/// The page of work to try.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct BuildPage {
    /// The build's id, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Its task's title.
    pub title: String,
    /// Where it stands, in a few words.
    pub state: String,
    /// The area that did it, for `Act`; `None` once it is closed.
    pub area: Option<String>,
    /// What to open and what to look for, as HTML.
    pub to_try: String,
    /// What was built, as HTML.
    pub built: String,
    /// The rest that is known.
    pub facts: Vec<page::Fact>,
    /// The plan, as HTML.
    pub plan: String,
    /// How far trying it is.
    pub trying: Option<TryPart>,
    /// The user can ask for a change now.
    pub changes: bool,
    /// What else can be done with it; the first is the main one.
    pub offers: Vec<Offer>,
}

/// How far trying a build is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TryPart {
    /// In words.
    pub text: String,
    /// It went wrong: what was printed, whole.
    pub failed: Option<String>,
}

/// The unfinished builds of the open efforts.
fn open(snap: &Snapshot) -> impl Iterator<Item = (&Effort, &Build)> {
    let efforts = snap.efforts.iter();
    efforts
        .filter(|e| e.status == EffortStatus::Open)
        .filter_map(|e| Some((e, e.build.as_ref()?)))
        .filter(|(_, b)| b.stage != BuildStage::Done)
}

fn is_landing(snap: &Snapshot, build: &Build) -> bool {
    let mut jobs = snap.areas.iter().flat_map(|a| &a.jobs);
    jobs.any(|j| j.build == Some(build.id) && j.state.is_open())
}

/// The builds that wait to be tried, then those whose finished work waits to be merged. While an
/// area lands one, it is on the area's row.
fn trials(snap: &Snapshot) -> impl Iterator<Item = &Build> {
    let at = |stage| {
        open(snap)
            .map(|(_, b)| b)
            .filter(move |b| b.stage == stage && !is_landing(snap, b))
    };
    at(BuildStage::Try).chain(at(BuildStage::Land))
}

/// Their rows.
pub fn rows(snap: &Snapshot) -> Vec<Trial> {
    trials(snap)
        .map(|b| Trial {
            id: b.id.0,
            title: visible(&side::title(snap, b.task).unwrap_or_default()),
            note: match b.stage {
                BuildStage::Try => first_line(&b.to_try),
                _ => "Waits for its pull request to be merged".into(),
            },
            waits: b.stage == BuildStage::Try,
        })
        .collect()
}

/// The tasks that show with their build.
pub fn tasks(snap: &Snapshot) -> impl Iterator<Item = TaskId> {
    trials(snap).map(|b| b.task)
}

fn first_line(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty());
    let line = line.unwrap_or("See what was built").trim();
    visible(
        &line
            .trim_start_matches(['#', '-', ' '])
            .replace(['`', '*'], ""),
    )
}

/// The inbox item that asks for a go on `task`.
pub fn asks_go(snap: &Snapshot, task: TaskId) -> Option<u64> {
    let build = open(snap).find(|(_, b)| b.task == task && b.waits_for_go())?;
    let of = |input: &serde_json::Value| input.get("build")?.as_i64();
    let mut items = snap.inbox.iter();
    let item = items.find(|i| {
        matches!(&i.kind, InboxKind::Permission { tool, input, .. }
            if tool == PLAN_PERMISSION && of(input) == Some(build.1.id.0))
    })?;
    Some(item.id.0)
}

/// Where the planned work on `task` stands, when nobody works on it now.
pub fn stands(snap: &Snapshot, task: TaskId) -> Option<&'static str> {
    let (_, build) = open(snap).find(|(_, b)| b.task == task)?;
    Some(match build.stage {
        BuildStage::Shape if build.asked.is_some() => "Its plan is being changed",
        BuildStage::Shape => "Its plan waits for your go",
        BuildStage::Build => "It has your go. The coordinator gives it to an area",
        BuildStage::Try => "Built, and waits for you to try it",
        BuildStage::Land => "Waits for its pull request to be merged",
        BuildStage::Done => return None,
    })
}

/// What a plan's request shows beyond its text.
pub struct Go {
    /// The task, the area and what follows from the size.
    pub facts: Vec<(&'static str, String)>,
    /// The other size.
    pub offers: Vec<Offer>,
    /// Too much waits to be tried already.
    pub caution: Option<String>,
}

/// About the plan of the build `id`; `None` when it is gone.
pub fn go(snap: &Snapshot, id: BuildId) -> Option<Go> {
    let (_, build) = open(snap).find(|(_, b)| b.id == id)?;
    let area = snap.areas.iter().find(|a| a.id == build.area);
    let area = area.map_or_else(|| "a closed area".into(), |a| visible(&a.name));
    let after = match (build.is_tried(), build.try_first) {
        (false, _) => format!("One job in {area}. Nobody reviews it, and you are not asked again"),
        (true, true) => format!("One job in {area} and a review. You try it before it lands"),
        (true, false) => format!("One job in {area} and a review. It lands, then you try it"),
    };
    let task = side::title(snap, build.task).unwrap_or_default();
    let (size, title) = if build.is_tried() {
        (JobSize::Small, "Make it small")
    } else {
        (JobSize::Medium, "Make it medium")
    };
    let limit = snap.to_try_limit;
    let wait = open(snap).filter(|(_, b)| b.stage == BuildStage::Try);
    let wait = wait.count();
    // Small work never waits for the user, so it goes through.
    let full = build.is_tried() && wait >= usize::try_from(limit).unwrap_or(usize::MAX);
    Some(Go {
        facts: vec![
            ("Task", format!("#{} {task}", build.task.0)),
            ("After your go", after),
        ],
        offers: vec![offer(snap, title, Direct::BuildSize { build: id.0, size })],
        caution: full.then(|| {
            format!("{wait} finished builds wait for you to try them. Better try those first.")
        }),
    })
}

fn offer(snap: &Snapshot, title: &str, what: Direct) -> Offer {
    Offer {
        group: "This work".into(),
        title: title.into(),
        note: None,
        on: false,
        act: Act::Direct {
            project: board::project(snap),
            what,
        },
    }
}

/// Its last job that finished: what is there to try.
fn built(snap: &Snapshot, id: BuildId) -> Option<&Job> {
    let jobs = snap.areas.iter().flat_map(|a| &a.jobs);
    jobs.filter(|j| j.build == Some(id) && j.state == JobState::Done)
        .max_by_key(|j| j.id)
}

/// The page of the build `id`; `None` once it does not wait any more.
pub fn page(snap: &Snapshot, id: BuildId) -> Option<BuildPage> {
    let build = trials(snap).find(|b| b.id == id)?;
    let to_be_tried = build.stage == BuildStage::Try;
    let area = snap.areas.iter().find(|a| a.id == build.area);
    let job = built(snap, id);
    let mut passed = job.into_iter().flat_map(|j| j.passed.iter().rev());
    let work = passed.find(|p| p.stage == Stage::Build && p.result == StageResult::Pass);

    let now = snap.trying.as_ref().filter(|t| t.build == id);
    let trying = now.map(|t| {
        let (text, failed) = match &t.state {
            TryState::Waiting { on } => {
                (format!("It starts by itself after {}", visible(on)), None)
            }
            TryState::Preparing => ("Getting it ready".into(), None),
            TryState::Running => ("It runs now".into(), None),
            TryState::Failed { output } => ("It did not run".into(), Some(visible_lines(output))),
        };
        TryPart { text, failed }
    });
    let runs = trying.as_ref().is_some_and(|t| t.failed.is_none());

    let mut offers = Vec::new();
    if to_be_tried {
        offers.push(offer(snap, "Good", Direct::Good { build: id.0 }));
        if runs {
            offers.push(offer(snap, "Stop trying", Direct::StopTrying));
        } else if snap.can_try {
            offers.push(offer(snap, "Try it", Direct::TryBuild { build: id.0 }));
        }
    } else {
        offers.push(offer(snap, "Look again", Direct::LookForMerge));
        let merged = Direct::Good { build: id.0 };
        offers.push(offer(snap, "It is merged", merged));
    }

    let fact = |name: &str, value: String| page::Fact {
        name: name.into(),
        value,
    };
    let mut facts = Vec::new();
    facts.extend(area.map(|a| fact("Built by", visible(&a.name))));
    if let Some(branch) = job.and_then(|j| j.branch.as_deref()) {
        facts.push(fact("Branch", visible(branch)));
    }
    if let Some(commit) = work.and_then(|p| p.commit.as_deref()) {
        facts.push(fact(
            "Last commit",
            visible(commit.get(..10).unwrap_or(commit)),
        ));
    }
    Some(BuildPage {
        id: id.0,
        title: visible(&side::title(snap, build.task).unwrap_or_default()),
        state: match (build.stage, build.try_first) {
            (BuildStage::Try, true) => "Not landed yet: it lands once you say it is good",
            (BuildStage::Try, false) => "It has landed",
            _ => "Waits for its pull request to be merged",
        }
        .into(),
        area: area.map(|a| dovetail_api::area::area_agent(a.id).0),
        to_try: format::markdown(&build.to_try),
        built: work.map_or_else(String::new, |p| {
            format::markdown(&format!("{}\n\n{}", p.why, p.page))
        }),
        facts,
        plan: format::markdown(&build.plan),
        trying,
        changes: to_be_tried,
        offers,
    })
}

/// [`visible`] for several lines.
fn visible_lines(text: &str) -> String {
    let lines: Vec<_> = text.lines().map(visible).collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::effort::Trying;

    fn world() -> Snapshot {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig {
            builds: true,
            ..dovetail_mock::MockConfig::default()
        });
        mock.state().clone()
    }

    fn titles(page: &BuildPage) -> Vec<&str> {
        page.offers.iter().map(|o| o.title.as_str()).collect()
    }

    /// The limit is a word of caution for work that will wait for the user, never for small work.
    #[test]
    fn a_plan_says_what_follows_the_go_and_when_too_much_waits() {
        let mut snap = world();
        let plan = BuildId(2);
        let shown = go(&snap, plan).unwrap();
        assert!(shown.facts[1].1.contains("a review"), "{:?}", shown.facts);
        assert_eq!(shown.caution, None);
        snap.to_try_limit = 1;
        assert!(go(&snap, plan).unwrap().caution.is_some());
        for effort in &mut snap.efforts {
            if let Some(build) = effort.build.as_mut().filter(|b| b.id == plan) {
                build.size = JobSize::Small;
            }
        }
        let shown = go(&snap, plan).unwrap();
        assert_eq!(shown.caution, None);
        assert_eq!(shown.offers[0].title, "Make it medium");
    }

    #[test]
    fn the_page_offers_what_can_be_done_now() {
        let mut snap = world();
        let id = BuildId(1);
        assert_eq!(titles(&page(&snap, id).unwrap()), ["Good", "Try it"]);
        snap.trying = Some(Trying {
            build: id,
            state: TryState::Running,
        });
        assert_eq!(titles(&page(&snap, id).unwrap()), ["Good", "Stop trying"]);
        snap.trying = Some(Trying {
            build: id,
            state: TryState::Failed {
                output: "no such file".into(),
            },
        });
        let shown = page(&snap, id).unwrap();
        assert_eq!(titles(&shown), ["Good", "Try it"]);
        assert_eq!(
            shown.trying.unwrap().failed.as_deref(),
            Some("no such file")
        );
        // A project without a way to run it has no such button.
        (snap.trying, snap.can_try) = (None, false);
        assert_eq!(titles(&page(&snap, id).unwrap()), ["Good"]);

        let landing = page(&snap, BuildId(3)).unwrap();
        assert!(!landing.changes);
        assert_eq!(titles(&landing), ["Look again", "It is merged"]);
        // While an area works on it, it is on the area's row and nowhere else.
        snap.areas[1].jobs[1].state = JobState::Running;
        assert_eq!(page(&snap, BuildId(3)), None);
        assert_eq!(rows(&snap).len(), 1);
    }
}
