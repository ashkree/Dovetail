//! The pages of what the user does directly: a task, work to try, the goals, the usage limits, the settings.
//! Each comes with its choices: an [`Offer`] says in words what it does, and carries the act.

use dovetail_api::agent::{Agent, AgentKind, AgentStatus, HOME_AGENT, PermissionMode};
use dovetail_api::app::{AppCommand, AppEvent, Setting, Settings};
use dovetail_api::area::{JobState, area_agent};
use dovetail_api::effort::{BuildId, CriterionState, EffortStatus, UNSORTED_EFFORT};
use dovetail_api::model::{DriverKind, ModelOption, ReasoningEffort, model_option_index};
use dovetail_api::project::ProjectKind;
use dovetail_api::status::{DriverUsage, StatusCommand, StatusEvent};
use dovetail_api::task::{Bucket, TaskId, TaskStatus};
use dovetail_api::{Command, Event, Snapshot};
use serde::{Deserialize, Serialize};

use super::{Answer, Shown, home};
use super::{area, build};
use crate::act::{Act, Effect};
use crate::direct::Direct;
use crate::format::{self, visible};

/// Which of these pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Board {
    /// A task.
    Task {
        /// Its number.
        #[cfg_attr(test, ts(type = "number"))]
        task: i64,
    },
    /// Work to try, or that waits to be merged.
    Build {
        /// The build's id.
        #[cfg_attr(test, ts(type = "number"))]
        build: i64,
    },
    /// The goals.
    Goals,
    /// The usage limits.
    Usage,
    /// The settings.
    Settings,
}

/// One of these pages while it is open.
#[derive(Debug, Clone)]
pub struct Looking {
    /// Which.
    pub board: Board,
    /// What it shows has been asked for.
    asked: bool,
    usage: Vec<DriverUsage>,
    settings: Option<Settings>,
}

/// Something the user can pick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Offer {
    /// The heading it stands under.
    pub group: String,
    /// What it is.
    pub title: String,
    /// What there is to know about it.
    pub note: Option<String>,
    /// It is so now.
    pub on: bool,
    /// What the page sends for it.
    pub act: Act,
}

/// A task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TaskPage {
    /// Its number.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Its title.
    pub title: String,
    /// Where it stands, in a few words.
    pub state: String,
    /// The worker on it, for `Act`.
    pub worker: Option<String>,
    /// Its notes, ready to insert.
    pub notes: String,
    /// The rest that is known: its goal, what it waits for.
    pub facts: Vec<super::page::Fact>,
    /// What can be done with it; the first is the main one.
    pub offers: Vec<Offer>,
}

/// The goals that are open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Goals {
    /// In the order they were made.
    pub goals: Vec<Goal>,
}

/// A goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Goal {
    /// Its id, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Its name.
    pub name: String,
    /// What it is to reach.
    pub about: String,
    /// What must be true.
    pub criteria: Vec<Criterion>,
}

/// One thing that must be true.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Criterion {
    /// Its id, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// What must be true.
    pub text: String,
    /// Where it stands.
    pub state: Stand,
    /// What an agent says it rests on.
    pub evidence: Option<String>,
}

/// Where a [`Criterion`] stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Stand {
    /// Not met.
    Open,
    /// An agent says it is met; that waits for the user.
    Claimed,
    /// Met.
    Met,
}

/// The usage limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Usage {
    /// Nothing has come yet.
    pub loading: bool,
    /// One for each set of models that share limits.
    pub pools: Vec<Pool>,
}

/// Models that share limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Pool {
    /// Whose, such as "Claude Code".
    pub name: String,
    /// The plan, the models, or why nothing is known.
    pub notes: Vec<String>,
    /// It could not be read.
    pub failed: bool,
    /// The limits, the shortest first.
    pub limits: Vec<Limit>,
}

/// One limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Limit {
    /// What it counts, such as "5-hour".
    pub name: String,
    /// How much is used, in percent.
    pub used: u32,
    /// When it starts again, in Unix milliseconds.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub resets_ms: Option<i64>,
}

/// The settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SettingsPage {
    /// Nothing has come yet.
    pub loading: bool,
    /// What can be set, under its headings.
    pub groups: Vec<SettingGroup>,
    /// The repos of the open project.
    pub repos: Vec<super::page::Fact>,
    /// The open project has code, or may have some.
    pub adds_repos: bool,
    /// The file with everything else.
    pub file: String,
}

/// Settings under one heading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SettingGroup {
    /// The heading.
    pub title: String,
    /// The settings.
    pub settings: Vec<SettingRow>,
}

/// One setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SettingRow {
    /// What it is.
    pub name: String,
    /// What it does.
    pub note: String,
    /// What it is now.
    pub value: String,
    /// What it can be.
    pub offers: Vec<Offer>,
}

/// Puts `board` on the page. The one that is there reads again what it shows.
pub fn open(board: Board, snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    if let Board::Task { task } = board
        && !snap.tasks.iter().any(|t| t.id.0 == task)
    {
        return vec![Effect::Tell(Answer::Failed {
            message: "That task is gone.".into(),
        })];
    }
    if let Board::Build { build } = board
        && build::page(snap, BuildId(build)).is_none()
    {
        return vec![Effect::Tell(Answer::Failed {
            message: "That work does not wait for you any more.".into(),
        })];
    }
    (shown.page, shown.round, shown.aside) = (None, None, None);
    (shown.report, shown.worker, shown.file) = (None, None, None);
    shown.board = Some(Looking {
        board,
        asked: false,
        usage: Vec::new(),
        settings: None,
    });
    Vec::new()
}

impl Looking {
    /// What the page has to ask the core for.
    pub fn wanted(&mut self) -> Option<Command> {
        if self.asked {
            return None;
        }
        self.asked = true;
        match self.board {
            Board::Usage => Some(Command::Status(StatusCommand::LoadUsage)),
            Board::Settings => Some(Command::App(AppCommand::LoadSettings)),
            Board::Task { .. } | Board::Build { .. } | Board::Goals => None,
        }
    }

    /// The answer may never come: asks again.
    pub fn ask_again(&mut self) {
        self.asked = false;
    }

    /// Takes what `event` answers. The usage may come in parts, one program after the other.
    pub fn take_in(&mut self, event: &Event) {
        match event {
            Event::Status(StatusEvent::UsageLoaded(reports)) => {
                for report in reports {
                    self.usage.retain(|r| r.driver != report.driver);
                    self.usage.push(report.clone());
                }
                self.usage.sort_by_key(|r| r.driver);
            }
            Event::App(AppEvent::SettingsLoaded(settings)) => {
                self.settings = Some(settings.clone());
            }
            _ => {}
        }
    }
}

/// The page of the task `id`; `None` when it is gone.
pub fn task(snap: &Snapshot, id: TaskId) -> Option<TaskPage> {
    let task = snap.tasks.iter().find(|t| t.id == id)?;
    let project = project(snap);
    let worker = snap.agents.iter().find(|a| {
        a.kind == AgentKind::Slice && a.task == Some(id) && a.status != AgentStatus::Done
    });
    let queued = snap.slice_queue.iter().any(|q| q.task == Some(id));
    let area = area::on_task(snap, id);
    let state = match (task.status, worker) {
        _ if let Some((area, job)) = area => match job.state {
            JobState::Queued => format!("{} does it when its turn comes", visible(&area.name)),
            JobState::Waiting => format!("{} stopped on it", visible(&area.name)),
            _ => format!("{} works on it", visible(&area.name)),
        },
        (_, Some(worker)) => format!("{} works on it", worker.name),
        _ if let Some(stands) = build::stands(snap, id) => stands.into(),
        _ if queued => "Its worker waits for a free place".into(),
        (TaskStatus::Todo, _) => match task.bucket {
            Some(Bucket::Now) => "Not started. It is up next".into(),
            _ => "Not started".into(),
        },
        (TaskStatus::InProgress, _) => "Begun, and nobody works on it now".into(),
        (TaskStatus::Review, _) => "Done, and waits to be checked".into(),
        (TaskStatus::Done, _) => "Finished".into(),
        (TaskStatus::Archived, _) => "Put away".into(),
    };
    let fact = |name: &str, value: String| super::page::Fact {
        name: name.into(),
        value,
    };
    let mut facts = Vec::new();
    let effort = snap.efforts.iter().find(|e| e.id == task.effort);
    if let Some(effort) = effort.filter(|e| e.id != UNSORTED_EFFORT) {
        facts.push(fact("Goal", goal_name(&effort.name)));
        let serves = effort
            .criteria
            .iter()
            .find(|c| Some(c.id) == task.criterion);
        facts.extend(serves.map(|c| fact("Is for", visible(&c.text))));
    }
    let waits: Vec<_> = snap
        .tasks
        .iter()
        .filter(|t| task.deps.contains(&t.id) && t.status != TaskStatus::Done)
        .map(|t| format!("#{} {}", t.id.0, visible(&t.title)))
        .collect();
    if !waits.is_empty() {
        facts.push(fact("Waits for", waits.join("\n")));
    }
    facts.extend(task.pr.map(|pr| fact("Pull request", format!("#{pr}"))));

    let offer = |title: String, what| Offer {
        group: "This task".into(),
        title,
        note: None,
        on: false,
        act: Act::Direct {
            project: project.clone(),
            what,
        },
    };
    let id = id.0;
    let over = matches!(task.status, TaskStatus::Done | TaskStatus::Archived);
    let mut offers = Vec::new();
    let repos = snap.project.as_ref().map_or(&[][..], |p| &p.repos);
    let research = snap
        .project
        .as_ref()
        .is_some_and(|p| p.kind == ProjectKind::Research);
    if !over
        && worker.is_none()
        && area.is_none()
        && !queued
        && !research
        && build::stands(snap, task.id).is_none()
    {
        match repos {
            [] | [_] => offers.push(offer(
                "Start a worker".into(),
                Direct::StartWorker {
                    task: id,
                    repo: None,
                },
            )),
            many => offers.extend(many.iter().map(|repo| {
                offer(
                    format!("Start a worker in {}", repo.name),
                    Direct::StartWorker {
                        task: id,
                        repo: Some(repo.name.clone()),
                    },
                )
            })),
        }
    }
    offers.push(offer(
        if over { "Open it again" } else { "Finish it" }.into(),
        Direct::FinishTask {
            task: id,
            done: !over,
        },
    ));
    if task.status == TaskStatus::Todo {
        let way = |up| Direct::MoveTask { task: id, up };
        offers.push(offer("Move it up".into(), way(true)));
        offers.push(offer("Move it down".into(), way(false)));
    }
    Some(TaskPage {
        id,
        title: visible(&task.title),
        state,
        worker: match area {
            Some((area, _)) => Some(area_agent(area.id).0),
            None => worker.map(|w| w.id.0.clone()),
        },
        notes: format::markdown(&task.notes),
        facts,
        offers,
    })
}

pub(super) fn project(snap: &Snapshot) -> String {
    snap.project
        .as_ref()
        .map_or_else(String::new, |p| p.id.0.clone())
}

/// `guest-checkout` as "Guest checkout".
pub(super) fn goal_name(name: &str) -> String {
    capital(&visible(&name.replace('-', " ")))
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

/// How many criteria an agent says are met, which wait for the user.
pub fn claims(snap: &Snapshot) -> usize {
    let open = snap
        .efforts
        .iter()
        .filter(|e| e.status == EffortStatus::Open);
    open.flat_map(|e| &e.criteria)
        .filter(|c| c.state == CriterionState::Claimed)
        .count()
}

/// The open goals. "Unsorted" is where tasks without a goal are, so it shows only when it has
/// criteria.
pub fn goals(snap: &Snapshot) -> Goals {
    let open = snap
        .efforts
        .iter()
        .filter(|e| e.status == EffortStatus::Open);
    let goals = open
        .filter(|e| e.id != UNSORTED_EFFORT || !e.criteria.is_empty())
        .map(|e| Goal {
            id: e.id.0,
            name: goal_name(&e.name),
            about: visible(&e.question_or_goal),
            criteria: e
                .criteria
                .iter()
                .map(|c| Criterion {
                    id: c.id.0,
                    text: visible(&c.text),
                    state: match c.state {
                        CriterionState::Open => Stand::Open,
                        CriterionState::Claimed => Stand::Claimed,
                        CriterionState::Met => Stand::Met,
                    },
                    evidence: c.evidence.as_deref().map(visible),
                })
                .collect(),
        });
    Goals {
        goals: goals.collect(),
    }
}

/// The usage limits, as far as they have come.
pub fn usage(looking: &Looking) -> Usage {
    let mut pools = Vec::new();
    for report in &looking.usage {
        let label = report.driver.label();
        let mut notes: Vec<_> = report.plan.iter().map(|p| format!("Plan: {p}")).collect();
        notes.extend(report.note.as_deref().map(visible));
        if report.groups.is_empty() {
            if notes.is_empty() {
                notes.push("It named no limits.".into());
            }
            pools.push(Pool {
                name: label.into(),
                notes,
                failed: report.failed,
                limits: Vec::new(),
            });
            continue;
        }
        for (i, group) in report.groups.iter().enumerate() {
            let mut notes = if i == 0 { notes.clone() } else { Vec::new() };
            notes.extend(Some(visible(&group.models)).filter(|m| !m.is_empty()));
            let limits = group.windows.iter().map(|w| Limit {
                name: visible(&w.name),
                used: percent(w.used_fraction),
                resets_ms: w.resets_at_ms,
            });
            pools.push(Pool {
                name: match report.groups.len() {
                    1 => label.into(),
                    _ => format!("{label}: {}", visible(&group.name)),
                },
                notes,
                failed: report.failed,
                limits: limits.collect(),
            });
        }
    }
    Usage {
        loading: pools.is_empty(),
        pools,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to what fits"
)]
fn percent(part: f64) -> u32 {
    (part * 100.0).round().clamp(0.0, 999.0) as u32
}

/// The settings.
pub fn settings(snap: &Snapshot, looking: &Looking) -> SettingsPage {
    let Some(now) = &looking.settings else {
        return SettingsPage {
            loading: true,
            groups: Vec::new(),
            repos: Vec::new(),
            adds_repos: false,
            file: String::new(),
        };
    };
    let mut groups = Vec::new();
    if let Some(open) = &snap.project {
        groups.push(SettingGroup {
            title: "This project".into(),
            settings: vec![account(snap, open.account.as_deref(), &now.accounts)],
        });
    }
    let like_new = match &now.default_model {
        Some(model) => format!("As new sessions: {}", model_name(model)),
        None => "As new sessions".into(),
    };
    let (own, same) = ("Claude Code's own choice", like_new.as_str());
    groups.push(SettingGroup {
        title: "Models".into(),
        settings: vec![
            model(
                snap,
                "New sessions",
                "The coordinator and the workers. The ones that run keep theirs.",
                own,
                now.default_model.as_deref(),
                Setting::DefaultModel,
            ),
            model(
                snap,
                "Side chats",
                "Questions asked beside the work.",
                own,
                now.side_chat_model.as_deref(),
                Setting::SideChatModel,
            ),
            model(
                snap,
                "Home",
                "Who you talk to on the first screen.",
                same,
                now.home_model.as_deref(),
                Setting::HomeModel,
            ),
        ],
    });
    let gigabytes = |n: u32| format!("{n} GB");
    groups.push(SettingGroup {
        title: "Limits".into(),
        settings: vec![
            number(
                snap,
                "Workers at once",
                "More than this wait in the queue.",
                now.max_slices,
                1..=8,
                &|n| n.to_string(),
                Setting::MaxSlices,
            ),
            number(
                snap,
                "Goals at once",
                "More than this only gives a warning.",
                now.max_efforts,
                1..=8,
                &|n| n.to_string(),
                Setting::MaxEfforts,
            ),
            number(
                snap,
                "Memory of the coordinator",
                "It cannot take more than this.",
                now.coordinator_gb,
                1..=12,
                &gigabytes,
                Setting::CoordinatorGb,
            ),
            number(
                snap,
                "Memory of each worker",
                "It cannot take more than this.",
                now.slice_gb,
                1..=12,
                &gigabytes,
                Setting::SliceGb,
            ),
        ],
    });
    let repos = snap.project.as_ref().map_or(&[][..], |p| &p.repos);
    SettingsPage {
        loading: false,
        groups,
        repos: repos
            .iter()
            .map(|r| super::page::Fact {
                name: visible(&r.name),
                value: visible(&home::short(&r.path.display().to_string())),
            })
            .collect(),
        adds_repos: snap.project.is_some(),
        file: home::short(&now.file),
    }
}

fn account(snap: &Snapshot, now: Option<&str>, known: &[String]) -> SettingRow {
    let offer = |name: Option<&str>| Offer {
        group: "Account".into(),
        title: name.map_or_else(|| "The usual one".into(), visible),
        note: None,
        on: name == now,
        act: Act::Direct {
            project: project(snap),
            what: Direct::Account {
                name: name.map(str::to_owned),
            },
        },
    };
    let named = known.iter().map(|n| offer(Some(n)));
    SettingRow {
        name: "Account".into(),
        note: "Which Claude account its sessions run under, from their next start on.".into(),
        value: now.map_or_else(|| "The usual one".into(), visible),
        offers: std::iter::once(offer(None)).chain(named).collect(),
    }
}

/// The offers that change a setting under `name`.
fn setting(snap: &Snapshot, name: &str, title: String, on: bool, setting: Setting) -> Offer {
    Offer {
        group: name.into(),
        title,
        note: None,
        on,
        act: Act::Direct {
            project: project(snap),
            what: Direct::Set { setting },
        },
    }
}

fn model(
    snap: &Snapshot,
    name: &str,
    note: &str,
    none: &str,
    now: Option<&str>,
    set: fn(Option<String>) -> Setting,
) -> SettingRow {
    let listed = snap
        .models
        .iter()
        .filter(|m| m.driver == DriverKind::Claude);
    let mut models: Vec<_> = listed.map(|m| m.name.as_str()).collect();
    // One from the file that is not on the list stays pickable.
    models.extend(now.filter(|now| !models.contains(now)));
    let offers = models.iter().map(|m| {
        let title = model_name(m);
        setting(
            snap,
            name,
            title,
            now == Some(m),
            set(Some((*m).to_owned())),
        )
    });
    SettingRow {
        name: name.into(),
        note: note.into(),
        value: now.map_or_else(|| none.into(), model_name),
        offers: std::iter::once(setting(snap, name, none.into(), now.is_none(), set(None)))
            .chain(offers)
            .collect(),
    }
}

fn number(
    snap: &Snapshot,
    name: &str,
    note: &str,
    now: u32,
    range: std::ops::RangeInclusive<u32>,
    words: &dyn Fn(u32) -> String,
    set: fn(u32) -> Setting,
) -> SettingRow {
    let beyond = Some(now).filter(|n| !range.contains(n));
    SettingRow {
        name: name.into(),
        note: note.into(),
        value: words(now),
        offers: range
            .chain(beyond)
            .map(|n| setting(snap, name, words(n), n == now, set(n)))
            .collect(),
    }
}

/// `opus` as "Opus", and `claude-opus-5-5` as it is.
fn model_name(name: &str) -> String {
    if name.chars().all(|c| c.is_ascii_alphabetic()) {
        capital(name)
    } else {
        visible(name)
    }
}

const EFFORTS: [(ReasoningEffort, &str); 5] = [
    (ReasoningEffort::Low, "Low"),
    (ReasoningEffort::Medium, "Medium"),
    (ReasoningEffort::High, "High"),
    (ReasoningEffort::Xhigh, "Extra high"),
    (ReasoningEffort::Max, "Highest"),
];

const MODES: [(PermissionMode, &str, &str); 3] = [
    (
        PermissionMode::Auto,
        "Works by itself",
        "Asks only about what looks risky",
    ),
    (
        PermissionMode::AcceptEdits,
        "Edits by itself",
        "Changes files, and asks about everything else",
    ),
    (PermissionMode::Manual, "Asks first", "Before every step"),
];

/// How a session runs, and how it could.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Runs {
    /// Its model, effort and permission mode, such as "Opus, high, asks first".
    pub line: String,
    /// The others.
    pub offers: Vec<Offer>,
}

/// How `agent` runs. Side chats only read, and Home's agent has no code: neither changes its
/// permission mode. `None` before the models are known.
pub fn runs(snap: &Snapshot, agent: &Agent) -> Option<Runs> {
    let act = |what| Act::Direct {
        project: project(snap),
        what,
    };
    let id = agent.id.0.clone();
    let on = agent
        .model
        .as_deref()
        .and_then(|m| model_option_index(&snap.models, agent.driver, m));
    let name = |m: &ModelOption| model_name(&m.name);
    let mut line: Vec<String> = Vec::new();
    line.extend(match on.and_then(|i| snap.models.get(i)) {
        Some(option) => Some(name(option)),
        None => agent.model.as_deref().map(visible),
    });
    let mut offers = Vec::new();
    for (i, option) in snap.models.iter().enumerate() {
        let own = option.driver == agent.driver;
        // Only the coordinator can go on in another program.
        if !own && agent.kind != AgentKind::Coordinator {
            continue;
        }
        offers.push(Offer {
            group: if own {
                "Model".into()
            } else {
                format!("In {}", option.driver.label())
            },
            title: name(option),
            note: option
                .resolved
                .as_deref()
                .filter(|r| *r != option.name)
                .map(visible),
            on: on == Some(i),
            act: act(if own {
                Direct::Model {
                    agent: id.clone(),
                    model: option.name.clone(),
                    effort: agent.effort.filter(|e| option.supports(*e)),
                }
            } else {
                Direct::OtherProgram {
                    agent: id.clone(),
                    driver: option.driver,
                    model: option.name.clone(),
                    sure: false,
                }
            }),
        });
    }
    if let Some(option) = on.and_then(|i| snap.models.get(i)) {
        for (effort, title) in EFFORTS.into_iter().filter(|(e, _)| option.supports(*e)) {
            let on = agent.effort == Some(effort);
            line.extend(on.then(|| title.to_lowercase()));
            offers.push(Offer {
                group: "Effort".into(),
                title: title.into(),
                note: None,
                on,
                act: act(Direct::Model {
                    agent: id.clone(),
                    model: option.name.clone(),
                    effort: Some(effort),
                }),
            });
        }
    }
    if matches!(
        agent.kind,
        AgentKind::Coordinator | AgentKind::Slice | AgentKind::Area
    ) && agent.id.0 != HOME_AGENT
    {
        for (mode, title, note) in MODES {
            let on = agent.permission_mode == mode;
            line.extend(on.then(|| title.to_lowercase()));
            offers.push(Offer {
                group: "What it may do".into(),
                title: title.into(),
                note: Some(note.into()),
                on,
                act: act(Direct::May {
                    agent: id.clone(),
                    mode,
                }),
            });
        }
    }
    (!line.is_empty() && !offers.is_empty()).then(|| Runs {
        line: capital(&line.join(", ")),
        offers,
    })
}
