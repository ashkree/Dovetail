//! Builds (ADR 0040): what a plan's request adds to a request, the page of work that the user
//! tries, and its row in the sidebar.

use dovetail_api::Snapshot;
use dovetail_api::area::{AreaId, JobSize};
use dovetail_api::effort::{Build, BuildId, BuildStage, Effort, EffortStatus, TryState};
use dovetail_api::inbox::{InboxKind, PLAN_PERMISSION};
use dovetail_api::task::{TaskId, TaskStatus};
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
    /// What it is about ([`title`]).
    pub title: String,
    /// What to open and what to look for, or what it waits for.
    pub note: String,
    /// It waits for the user.
    pub waits: bool,
}

/// The page of work to try, or of work in the queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct BuildPage {
    /// The build's id, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// What waits, for the page's tab.
    pub tab: String,
    /// What it is about ([`title`]).
    pub title: String,
    /// Where it stands, in a few words.
    pub state: String,
    /// The area that did it, for `Act`; `None` once it is closed, or when several do it.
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

/// What a build is about: its task, or its effort when it does several.
fn title(snap: &Snapshot, build: &Build) -> String {
    let title = match &build.jobs[..] {
        [job] => side::title(snap, job.task),
        _ => open(snap)
            .find(|(_, b)| b.id == build.id)
            .map(|(e, _)| board::goal_name(&e.name)),
    };
    visible(&title.unwrap_or_default())
}

fn area_name(snap: &Snapshot, id: AreaId) -> String {
    let area = snap.areas.iter().find(|a| a.id == id);
    area.map_or_else(|| "a closed area".into(), |a| visible(&a.name))
}

/// The areas a build needs, by name.
fn areas(snap: &Snapshot, build: &Build) -> String {
    let names = build.areas().into_iter().map(|a| area_name(snap, a));
    names.collect::<Vec<_>>().join(", ")
}

/// How much work a plan is: "3 jobs in 2 areas, 4 reviews".
fn weight(snap: &Snapshot, build: &Build) -> String {
    let count = |n: usize, one: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {one}s"),
    };
    if !build.is_large() {
        let area = areas(snap, build);
        return match build.reviews() {
            0 => format!("One job in {area}"),
            1 => format!("One job in {area} and a review"),
            n => format!("One job in {area} and {n} reviews"),
        };
    }
    format!(
        "{} in {}, {}",
        count(build.jobs.len(), "job"),
        count(build.areas().len(), "area"),
        count(build.reviews(), "review")
    )
}

/// The rows of the builds in the queue, the next one first.
pub fn queue(snap: &Snapshot) -> impl Iterator<Item = side::Queued> {
    snap.build_queue().into_iter().map(|b| side::Queued {
        name: areas(snap, b),
        job: Some(title(snap, b)),
        task: None,
        build: Some(b.id.0),
    })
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
            title: title(snap, b),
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
    let shown = trials(snap).chain(snap.build_queue());
    shown.flat_map(|b| b.jobs.iter().map(|j| j.task))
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
    let build = open(snap).find(|(_, b)| b.does(task) && b.waits_for_go())?;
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
    let (_, build) = open(snap).find(|(_, b)| b.does(task))?;
    Some(match build.stage {
        BuildStage::Shape if build.asked.is_some() => "Its plan is being changed",
        BuildStage::Shape => "Its plan waits for your go",
        BuildStage::Build if build.is_queued() => "It is in the queue",
        BuildStage::Build if is_review(snap, task) => "Built. The rest of the work is under way",
        BuildStage::Build => "It has your go. The coordinator gives it to an area",
        BuildStage::Try => "Built, and waits for you to try it",
        BuildStage::Land => "Waits for its pull request to be merged",
        BuildStage::Done => return None,
    })
}

fn is_review(snap: &Snapshot, task: TaskId) -> bool {
    let mut tasks = snap.tasks.iter();
    tasks.any(|t| t.id == task && t.status == TaskStatus::Review)
}

/// What a plan's request shows beyond its text.
pub struct Go {
    /// The tasks, the areas and what follows from the size.
    pub facts: Vec<(&'static str, String)>,
    /// The other size, when there is one.
    pub offers: Vec<Offer>,
    /// Too much waits to be tried already.
    pub caution: Option<String>,
}

/// About the plan of the build `id`; `None` when it is gone.
pub fn go(snap: &Snapshot, id: BuildId) -> Option<Go> {
    let (_, build) = open(snap).find(|(_, b)| b.id == id)?;
    let weight = weight(snap, build);
    let after = match (build.tried, build.try_first) {
        (false, _) if build.reviews() == 0 => {
            format!("{weight}. Nobody reviews it, and you are not asked again")
        }
        (false, _) => format!("{weight}. You are not asked again"),
        (true, true) => format!("{weight}. You try it before it lands"),
        (true, false) => format!("{weight}. It lands, then you try it"),
    };
    let tasks: Vec<String> = build
        .jobs
        .iter()
        .map(|j| {
            let title = visible(&side::title(snap, j.task).unwrap_or_default());
            if build.is_large() {
                format!("#{} {title} ({})", j.task.0, area_name(snap, j.area))
            } else {
                format!("#{} {title}", j.task.0)
            }
        })
        .collect();
    let stages: Vec<String> = build.stage_names().iter().map(|s| visible(s)).collect();
    // Several jobs are always large, and one never is.
    let others = snap.sizes.iter().map(|s| &s.size);
    let others = others.filter(|s| **s != build.size && **s != JobSize::LARGE);
    let offers = others
        .filter(|_| !build.is_large())
        .map(|size| {
            let what = Direct::BuildSize {
                build: id.0,
                size: size.clone(),
            };
            offer(snap, &format!("Make it {}", visible(size.as_str())), what)
        })
        .collect();
    let limit = snap.to_try_limit;
    let wait = open(snap).filter(|(_, b)| b.stage == BuildStage::Try);
    let wait = wait.count();
    // Small work never waits for the user, so it goes through.
    let full = build.tried && wait >= usize::try_from(limit).unwrap_or(usize::MAX);
    Some(Go {
        facts: vec![
            (
                if build.is_large() { "Tasks" } else { "Task" },
                tasks.join("; "),
            ),
            ("After your go", after),
            (
                "Stages",
                format!("{}: {}", visible(build.size.as_str()), stages.join(", ")),
            ),
        ],
        offers,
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

/// The page of the build `id`; `None` once it does not wait any more.
pub fn page(snap: &Snapshot, id: BuildId) -> Option<BuildPage> {
    if let Some(at) = snap.build_queue().iter().position(|b| b.id == id) {
        return Some(queued(snap, at));
    }
    let build = trials(snap).find(|b| b.id == id)?;
    let to_be_tried = build.stage == BuildStage::Try;
    let area = build.jobs.first().filter(|_| !build.is_large());
    let area = area.and_then(|j| snap.areas.iter().find(|a| a.id == j.area));
    let built = build.built.as_ref();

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
    facts.push(fact("Built by", areas(snap, build)));
    if let Some(branch) = built.and_then(|b| b.branch.as_deref()) {
        facts.push(fact("Branch", visible(branch)));
    }
    if let Some(commit) = built.and_then(|b| b.commit.as_deref()) {
        facts.push(fact(
            "Last commit",
            visible(commit.get(..10).unwrap_or(commit)),
        ));
    }
    Some(BuildPage {
        id: id.0,
        tab: if to_be_tried {
            "To try"
        } else {
            "To be merged"
        }
        .into(),
        title: title(snap, build),
        state: match (build.stage, build.try_first) {
            (BuildStage::Try, true) => "Not landed yet: it lands once you say it is good",
            (BuildStage::Try, false) => "It has landed",
            _ => "Waits for its pull request to be merged",
        }
        .into(),
        area: area.map(|a| dovetail_api::area::area_agent(a.id).0),
        to_try: format::markdown(&build.to_try),
        built: built.map_or_else(String::new, |b| format::markdown(&b.page)),
        facts,
        plan: format::markdown(&build.plan),
        trying,
        changes: to_be_tried,
        offers,
    })
}

/// The page of the build at place `at` of the queue.
fn queued(snap: &Snapshot, at: usize) -> BuildPage {
    let queue = snap.build_queue();
    let build = queue[at];
    let id = build.id.0;
    let mut offers = Vec::new();
    if at > 0 {
        let raise = Direct::MoveBuild {
            build: id,
            up: true,
        };
        offers.push(offer(snap, "Move it up", raise));
    }
    if at + 1 < queue.len() {
        let lower = Direct::MoveBuild {
            build: id,
            up: false,
        };
        offers.push(offer(snap, "Move it down", lower));
    }
    BuildPage {
        id,
        tab: "Queue".into(),
        title: title(snap, build),
        state: if at == 0 {
            "It is next, and starts by itself".into()
        } else {
            format!("Number {} in the queue. It starts by itself", at + 1)
        },
        area: None,
        to_try: String::new(),
        built: String::new(),
        facts: vec![page::Fact {
            name: "The work".into(),
            value: weight(snap, build),
        }],
        plan: format::markdown(&build.plan),
        trying: None,
        changes: false,
        offers,
    }
}

/// [`visible`] for several lines.
fn visible_lines(text: &str) -> String {
    let lines: Vec<_> = text.lines().map(visible).collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::area::JobState;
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
                let small = dovetail_api::area::SizeStages::standard().remove(0);
                build.set_size(&small, false);
            }
        }
        let shown = go(&snap, plan).unwrap();
        assert_eq!(shown.caution, None);
        assert_eq!(shown.offers[0].title, "Make it medium");
    }

    #[test]
    fn a_large_plan_says_its_weight_and_has_no_smaller_size() {
        let mut snap = world();
        let id = BuildId(4);
        for effort in &mut snap.efforts {
            if let Some(build) = effort.build.as_mut().filter(|b| b.id == id) {
                build.stage = BuildStage::Shape;
            }
        }
        let shown = go(&snap, id).unwrap();
        assert!(
            shown.facts[1]
                .1
                .starts_with("3 jobs in 2 areas, 4 reviews. "),
            "{:?}",
            shown.facts
        );
        assert!(shown.offers.is_empty());
    }

    /// A build in the queue is there and nowhere else, and can be moved from its page.
    #[test]
    fn the_queue_shows_builds_in_order_and_their_areas_as_off() {
        let snap = world();
        let mut state = crate::state::State::default();
        state.receive(dovetail_api::ServerMsg::Snapshot(snap.clone()));
        let shown = side::side(&state, &crate::view::Shown::default());
        let queue: Vec<_> = shown.queue.iter().filter_map(|q| q.build).collect();
        assert_eq!(queue, [4, 5]);
        assert!(shown.planned.iter().all(|t| t.title != "Keep tags"));
        assert_eq!(titles(&page(&snap, BuildId(4)).unwrap()), ["Move it down"]);
        assert_eq!(titles(&page(&snap, BuildId(5)).unwrap()), ["Move it up"]);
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
