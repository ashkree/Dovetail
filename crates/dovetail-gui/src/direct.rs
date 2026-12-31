//! What Dovetail does by itself when the user presses it, without an agent: tasks, goals, a
//! session's model, the project, the settings. Nothing here can send a prompt.

use dovetail_api::agent::{AgentCommand, AgentId, AgentKind, AgentStatus, PermissionMode};
use dovetail_api::app::{AppCommand, Setting};
use dovetail_api::area::{AreaCommand, AreaId, JobId, JobSize};
use dovetail_api::effort::{BuildId, CriterionId, EffortCommand, EffortId};
use dovetail_api::idea::{IdeaCommand, IdeaId};
use dovetail_api::journal::JournalCommand;
use dovetail_api::model::{DriverKind, ModelCommand, ReasoningEffort};
use dovetail_api::project::ProjectCommand;
use dovetail_api::task::{NewTask, TaskChange, TaskCommand, TaskId, TaskStatus};
use dovetail_api::worktree::WorktreeCommand;
use dovetail_api::{Command, Snapshot};
use serde::{Deserialize, Serialize};

use crate::act::{Act, Effect};
use crate::format::visible;
use crate::view::{Answer, Question, Shown, board, home, idea};

/// What a worker is told when its task says everything.
const BRIEF: &str = "Do this task.";
/// The most characters of a worker's name that comes from its task's title: what fits in the
/// sidebar beside what the worker does.
const NAME: usize = 20;

/// One of these things. `sure`: the user has said yes to the question that the first press asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Direct {
    /// Write down a new task.
    NewTask {
        /// Its title.
        title: String,
    },
    /// Give a task another title.
    RenameTask {
        /// The task.
        #[cfg_attr(test, ts(type = "number"))]
        task: i64,
        /// The title.
        title: String,
    },
    /// Move a task among the ones planned with it.
    MoveTask {
        /// The task.
        #[cfg_attr(test, ts(type = "number"))]
        task: i64,
        /// Before the one that comes first now, rather than after the next.
        up: bool,
    },
    /// Mark a task finished, or take that back.
    FinishTask {
        /// The task.
        #[cfg_attr(test, ts(type = "number"))]
        task: i64,
        /// Whether it is finished.
        done: bool,
    },
    /// Start a worker on a task.
    StartWorker {
        /// The task.
        #[cfg_attr(test, ts(type = "number"))]
        task: i64,
        /// The repo it works in. Without one, a project with several shows the task's page,
        /// which offers each.
        repo: Option<String>,
    },
    /// Close a worker.
    CloseWorker {
        /// The worker.
        agent: String,
        /// See [`Direct`].
        sure: bool,
    },
    /// Write an area's notes.
    AreaNotes {
        /// The area.
        #[cfg_attr(test, ts(type = "number"))]
        area: i64,
        /// All of them.
        notes: String,
        /// What they were before.
        from: String,
    },
    /// Give up an area's job.
    StopJob {
        /// The job.
        #[cfg_attr(test, ts(type = "number"))]
        job: i64,
        /// See [`Direct`].
        sure: bool,
    },
    /// Close an area.
    CloseArea {
        /// The area.
        #[cfg_attr(test, ts(type = "number"))]
        area: i64,
        /// See [`Direct`].
        sure: bool,
    },
    /// Say how big planned work is, before the go.
    BuildSize {
        /// The build.
        #[cfg_attr(test, ts(type = "number"))]
        build: i64,
        /// The size.
        #[cfg_attr(test, ts(type = "unknown"))]
        size: JobSize,
    },
    /// Move planned work one place in the queue.
    MoveBuild {
        /// The build.
        #[cfg_attr(test, ts(type = "number"))]
        build: i64,
        /// Up, else down.
        up: bool,
    },
    /// Say that built work is good, or that it is merged.
    Good {
        /// The build.
        #[cfg_attr(test, ts(type = "number"))]
        build: i64,
    },
    /// Have something about built work changed.
    ChangeBuild {
        /// The build.
        #[cfg_attr(test, ts(type = "number"))]
        build: i64,
        /// What.
        words: String,
    },
    /// Run built work, to try it.
    TryBuild {
        /// The build.
        #[cfg_attr(test, ts(type = "number"))]
        build: i64,
    },
    /// Stop what runs to be tried.
    StopTrying,
    /// Start working out an idea.
    StartIdea {
        /// The first words about it.
        text: String,
        /// Its page opens beside the chat.
        page: bool,
    },
    /// Send an idea's page to the coordinator.
    SendIdea {
        /// The idea.
        #[cfg_attr(test, ts(type = "number"))]
        idea: i64,
    },
    /// Close an idea.
    CloseIdea {
        /// The idea.
        #[cfg_attr(test, ts(type = "number"))]
        idea: i64,
        /// See [`Direct`].
        sure: bool,
    },
    /// Look whether the open pull requests are merged.
    LookForMerge,
    /// Write down one more thing that must be true for a goal.
    AddCriterion {
        /// The goal.
        #[cfg_attr(test, ts(type = "number"))]
        goal: i64,
        /// What must be true.
        text: String,
    },
    /// Say it in other words.
    EditCriterion {
        /// The criterion.
        #[cfg_attr(test, ts(type = "number"))]
        criterion: i64,
        /// What must be true.
        text: String,
    },
    /// Take it away.
    RemoveCriterion {
        /// The criterion.
        #[cfg_attr(test, ts(type = "number"))]
        criterion: i64,
        /// See [`Direct`].
        sure: bool,
    },
    /// Agree that it is met.
    ApproveCriterion {
        /// The criterion.
        #[cfg_attr(test, ts(type = "number"))]
        criterion: i64,
    },
    /// Say that it is not.
    ReturnCriterion {
        /// The criterion.
        #[cfg_attr(test, ts(type = "number"))]
        criterion: i64,
        /// Why, for whoever claimed it.
        why: Option<String>,
    },
    /// Give a session another model or effort.
    Model {
        /// The session.
        agent: String,
        /// The model.
        model: String,
        /// The effort; `None` for the model's own.
        #[cfg_attr(test, ts(type = "unknown"))]
        effort: Option<ReasoningEffort>,
    },
    /// Move the coordinator to a model of the other program, in a new session.
    OtherProgram {
        /// The coordinator.
        agent: String,
        /// The program.
        #[cfg_attr(test, ts(type = "unknown"))]
        driver: DriverKind,
        /// The model.
        model: String,
        /// See [`Direct`].
        sure: bool,
    },
    /// Set what a session may do without asking.
    May {
        /// The session.
        agent: String,
        /// How it asks.
        #[cfg_attr(test, ts(type = "unknown"))]
        mode: PermissionMode,
    },
    /// Go on in a new session that is told where this one was.
    Handoff {
        /// The session.
        agent: String,
    },
    /// Go on in a new session that knows nothing of this one.
    FreshStart {
        /// The session.
        agent: String,
        /// See [`Direct`].
        sure: bool,
    },
    /// Add a repo to the open project.
    AddRepo {
        /// A folder in it, as typed: `~` is the home folder.
        path: String,
    },
    /// Choose the Claude account of the open project.
    Account {
        /// Its name; `None` for the usual one.
        name: Option<String>,
    },
    /// Change a setting.
    Set {
        /// Which, and what it becomes.
        #[cfg_attr(test, ts(type = "unknown"))]
        setting: Setting,
    },
}

/// Does `what`, or asks first.
pub fn perform(what: Direct, snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    if let Some(question) = question(&what, snap) {
        return vec![Effect::Tell(Answer::Ask { question })];
    }
    let text = |text: String| Some(text.trim().to_owned()).filter(|t| !t.is_empty());
    let update = |task, change| {
        Command::Task(TaskCommand::Update {
            id: TaskId(task),
            patch: vec![change],
        })
    };
    let project = snap.project.as_ref().map(|p| p.id.clone());
    let command = match what {
        Direct::NewTask { title } => text(title).map(|title| {
            Command::Task(TaskCommand::Create(NewTask {
                title,
                p_level: None,
                bucket: None,
                notes: String::new(),
                follow_up_of: None,
                pr: None,
                related: Vec::new(),
                effort: None,
                criterion: None,
            }))
        }),
        Direct::RenameTask { task, title } => {
            text(title).map(|title| update(task, TaskChange::Title(title)))
        }
        Direct::MoveTask { task, up } => Some(Command::Task(TaskCommand::Reorder {
            id: TaskId(task),
            delta: if up { -1 } else { 1 },
        })),
        Direct::FinishTask { task, done } => {
            let status = if done {
                TaskStatus::Done
            } else {
                TaskStatus::Todo
            };
            Some(update(task, TaskChange::Status(status)))
        }
        Direct::StartWorker { task, repo } => {
            let several = snap.project.as_ref().is_some_and(|p| p.repos.len() > 1);
            if several && repo.is_none() {
                return board::open(board::Board::Task { task }, snap, shown);
            }
            worker_name(task, snap).map(|name| {
                Command::Agent(AgentCommand::NewSlice {
                    task: Some(TaskId(task)),
                    name,
                    brief: BRIEF.into(),
                    repo,
                })
            })
        }
        Direct::CloseWorker { agent, .. } => Some(Command::Agent(AgentCommand::CloseSlice {
            agent: AgentId(agent),
        })),
        Direct::AreaNotes { area, notes, from } => Some(Command::Area(AreaCommand::SetNotes {
            area: AreaId(area),
            notes,
            from,
        })),
        Direct::StopJob { job, .. } => {
            Some(Command::Area(AreaCommand::StopJob { job: JobId(job) }))
        }
        Direct::CloseArea { area, .. } => {
            Some(Command::Area(AreaCommand::Close { area: AreaId(area) }))
        }
        Direct::BuildSize { build, size } => Some(Command::Effort(EffortCommand::SetBuildSize {
            build: BuildId(build),
            size,
        })),
        Direct::MoveBuild { build, up } => Some(Command::Effort(EffortCommand::MoveBuild {
            build: BuildId(build),
            up,
        })),
        Direct::Good { build } => Some(Command::Effort(EffortCommand::Good {
            build: BuildId(build),
        })),
        Direct::ChangeBuild { build, words } => text(words).map(|words| {
            Command::Effort(EffortCommand::ChangeBuild {
                build: BuildId(build),
                words,
            })
        }),
        Direct::TryBuild { build } => Some(Command::Effort(EffortCommand::TryBuild {
            build: BuildId(build),
        })),
        Direct::StopTrying => Some(Command::Effort(EffortCommand::StopTrying)),
        Direct::StartIdea { text: said, page } => text(said).map(|text| {
            shown.starting = Some(idea::Starting::new(snap, page));
            Command::Idea(IdeaCommand::Start { text })
        }),
        Direct::SendIdea { idea } => Some(Command::Idea(IdeaCommand::Send { idea: IdeaId(idea) })),
        Direct::CloseIdea { idea, .. } => {
            Some(Command::Idea(IdeaCommand::Close { idea: IdeaId(idea) }))
        }
        Direct::LookForMerge => Some(Command::Worktree(WorktreeCommand::Refresh)),
        Direct::AddCriterion { goal, text: said } => text(said).map(|text| {
            Command::Effort(EffortCommand::AddCriterion {
                effort: EffortId(goal),
                text,
            })
        }),
        Direct::EditCriterion {
            criterion,
            text: said,
        } => text(said).map(|text| {
            Command::Effort(EffortCommand::UpdateCriterion {
                id: CriterionId(criterion),
                text,
            })
        }),
        Direct::RemoveCriterion { criterion, .. } => {
            Some(Command::Effort(EffortCommand::RemoveCriterion {
                id: CriterionId(criterion),
            }))
        }
        Direct::ApproveCriterion { criterion } => {
            Some(Command::Effort(EffortCommand::ApproveCriterion {
                id: CriterionId(criterion),
            }))
        }
        Direct::ReturnCriterion { criterion, why } => {
            Some(Command::Effort(EffortCommand::ReturnCriterion {
                id: CriterionId(criterion),
                reason: why.and_then(text),
            }))
        }
        Direct::Model {
            agent,
            model,
            effort,
        } => Some(Command::Model(ModelCommand::Set {
            agent: AgentId(agent),
            model,
            effort,
        })),
        Direct::OtherProgram {
            agent,
            driver,
            model,
            ..
        } => Some(Command::Model(ModelCommand::SwitchDriver {
            agent: AgentId(agent),
            driver,
            model,
            effort: None,
            handoff: true,
        })),
        Direct::May { agent, mode } => Some(Command::Agent(AgentCommand::SetPermissionMode {
            agent: AgentId(agent),
            mode,
        })),
        Direct::Handoff { agent } => Some(Command::Journal(match coordinates(&agent, snap) {
            true => JournalCommand::Handoff,
            false => JournalCommand::HandoffAgent {
                agent: AgentId(agent),
            },
        })),
        Direct::FreshStart { agent, .. } => {
            Some(Command::Journal(match coordinates(&agent, snap) {
                true => JournalCommand::FreshSession,
                false => JournalCommand::FreshAgent {
                    agent: AgentId(agent),
                },
            }))
        }
        Direct::AddRepo { path } => project.zip(text(path)).map(|(project, path)| {
            Command::Project(ProjectCommand::AddRepo {
                project,
                path: path.into(),
                name: None,
            })
        }),
        Direct::Account { name } => {
            project.map(|id| Command::Project(ProjectCommand::SetAccount { id, account: name }))
        }
        Direct::Set { setting } => Some(Command::App(AppCommand::ChangeSetting(setting))),
    };
    command.map(Effect::Send).into_iter().collect()
}

fn coordinates(agent: &str, snap: &Snapshot) -> bool {
    let agent = snap.agents.iter().find(|a| a.id.0 == agent);
    agent.is_some_and(|a| a.kind == AgentKind::Coordinator)
}

/// What to ask before `what`; `None` when it can just be done.
fn question(what: &Direct, snap: &Snapshot) -> Option<Question> {
    let ask = |title: String, text: &str, yes: &str, sure: Direct| Question {
        title,
        text: text.into(),
        message: None,
        yes: yes.into(),
        no: "Not now".into(),
        act: Act::Direct {
            project: snap
                .project
                .as_ref()
                .map_or_else(String::new, |p| p.id.0.clone()),
            what: sure,
        },
    };
    match what {
        Direct::CloseWorker { agent, sure: false } => {
            let name = snap.agents.iter().find(|a| a.id.0 == *agent)?.name.clone();
            Some(ask(
                format!("Close {name}?"),
                "It stops, even in the middle of something. If its copy of the code holds work \
                 that is nowhere else, you are asked again before that goes.",
                "Close it",
                Direct::CloseWorker {
                    agent: agent.clone(),
                    sure: true,
                },
            ))
        }
        Direct::StopJob { job, sure: false } => Some(ask(
            "Stop this job?".into(),
            "The area stops, even in the middle of something. What it committed stays on its \
             branch, and the job does not go on.",
            "Stop it",
            Direct::StopJob {
                job: *job,
                sure: true,
            },
        )),
        Direct::CloseIdea { idea, sure: false } => {
            let idea = snap.ideas.iter().find(|i| i.id.0 == *idea)?;
            let title = visible(&idea.title);
            let text = match (idea.page.trim().is_empty(), idea.sent_ms, idea.changed) {
                (true, ..) => "Its chat ends, and nothing of it is written down.".to_owned(),
                (_, Some(_), false) => format!(
                    "Its chat ends. The coordinator has its page, which stays in {}.",
                    home::short(&idea.file.display().to_string())
                ),
                _ => format!(
                    "Its chat ends, and the coordinator does not get its page as it is now. The page \
                     stays in {}.",
                    home::short(&idea.file.display().to_string())
                ),
            };
            let sure = Direct::CloseIdea {
                idea: idea.id.0,
                sure: true,
            };
            Some(ask(format!("Close “{title}”?"), &text, "Close it", sure))
        }
        Direct::CloseArea { area, sure: false } => {
            let name = &snap.areas.iter().find(|a| a.id.0 == *area)?.name;
            Some(ask(
                format!("Close {name}?"),
                "Its notes go with it. To keep them, ask the coordinator to merge it into another \
                 area instead.",
                "Close it",
                Direct::CloseArea {
                    area: *area,
                    sure: true,
                },
            ))
        }
        Direct::RemoveCriterion {
            criterion,
            sure: false,
        } => {
            let all = snap
                .efforts
                .iter()
                .flat_map(|e| &e.criteria)
                .find(|c| c.id.0 == *criterion);
            Some(ask(
                format!("Remove “{}”?", all?.text),
                "The goal is then reached without it. Tasks that were for it stay.",
                "Remove it",
                Direct::RemoveCriterion {
                    criterion: *criterion,
                    sure: true,
                },
            ))
        }
        Direct::OtherProgram {
            agent,
            driver,
            model,
            sure: false,
        } => Some(ask(
            format!("Go on in {}?", driver.label()),
            "That is another program, so the coordinator starts a new session there. It is told \
             where this one was. This chat is kept, and not continued.",
            "Go on there",
            Direct::OtherProgram {
                agent: agent.clone(),
                driver: *driver,
                model: model.clone(),
                sure: true,
            },
        )),
        Direct::FreshStart { agent, sure: false } => Some(ask(
            "Start fresh?".into(),
            "A new session begins that knows nothing of this chat. The tasks stay, and this chat \
             is kept. Pick “Handoff” instead to have it told where this one was.",
            "Start fresh",
            Direct::FreshStart {
                agent: agent.clone(),
                sure: true,
            },
        )),
        _ => None,
    }
}

/// A name for the worker on `task`, from the task's title and like no other's; `None` when the
/// task is gone. It is also the name of the branch.
fn worker_name(task: i64, snap: &Snapshot) -> Option<String> {
    let title = &snap.tasks.iter().find(|t| t.id.0 == task)?.title;
    let mut name = String::new();
    for word in title
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        if name.len() + 1 + word.len() > NAME {
            break;
        }
        if !name.is_empty() {
            name.push('-');
        }
        name.push_str(word);
    }
    if name.is_empty() {
        name = format!("task-{task}");
    }
    let taken = |name: &str| {
        let open = snap.agents.iter().filter(|a| a.status != AgentStatus::Done);
        open.map(|a| &a.name)
            .chain(snap.slice_queue.iter().map(|q| &q.name))
            .any(|n| n == name)
    };
    let numbered = (2..).map(|n| format!("{name}-{n}"));
    std::iter::once(name.clone())
        .chain(numbered)
        .find(|n| !taken(n))
}
