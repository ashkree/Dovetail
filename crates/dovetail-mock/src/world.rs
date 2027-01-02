//! The mock's starting state and the text it draws from.

use std::collections::BTreeMap;

use dovetail_api::area::{
    Area, AreaId, AreaPath, Job, JobId, JobSize, JobState, OwnStage, PassedStage, SizeStages,
    Stage, StageResult, StageWho, area_agent,
};
use dovetail_api::idea::{Idea, IdeaId, idea_agent};
use dovetail_api::{
    Snapshot,
    activity::{ActivityItem, ActivityKind, AgentMessage},
    agent::{
        Agent, AgentId, AgentKind, AgentStatus, PermissionMode, SessionLock, SlashCommand,
        TodoItem, TodoListId, TodoStatus, WorktreeRef,
    },
    conversation::{ConversationEntry, ConversationTail, EntryId, EntryKind},
    decision::{Alternative, Decision, DecisionAuthor, DecisionId},
    effort::{
        Criterion, CriterionId, CriterionState, Effort, EffortId, EffortKind, EffortStatus,
        UNSORTED_EFFORT, UNSORTED_EFFORT_NAME, WhereWasI,
    },
    inbox::{InboxId, InboxItem, InboxKind, OptionMark, RuleSuggestion},
    mcp::{McpServer, McpStatus, McpTool},
    model::{DriverKind, ModelOption, ReasoningEffort},
    project::{
        CrossProjectNeedsYou, CrossProjectNeedsYouKind, ProjectId, ProjectKind, ProjectSummary,
    },
    research::{Evidence, FindingId, SourceId},
    status::Totals,
    status::{UsageLimits, UsageStatus, UsageWindow},
    tangent::tangent_agent,
    task::{Bucket, PLevel, Task, TaskId, TaskStatus},
    worktree::{
        ChangeKind, Changes, DiffLine, FileChange, FileContent, Hunk, LineKind, PrLookup, PrState,
        PullRequest, SyncState, WorktreeDiff, WorktreeInfo, WorktreeSetup,
    },
};
use serde_json::json;

pub(crate) const COORDINATOR: &str = "coordinator";
pub(crate) const PROJECT_DIR: &str = "/home/you/src/dovetail";
pub(crate) const WORKTREES_DIR: &str =
    "/home/you/.local/share/dovetail/projects/dovetail/worktrees";

pub(crate) fn agent_id(id: &str) -> AgentId {
    AgentId(id.into())
}

pub(crate) fn task(
    id: i64,
    title: &str,
    status: TaskStatus,
    p_level: Option<PLevel>,
    bucket: Option<Bucket>,
    order: i64,
) -> Task {
    Task {
        id: TaskId(id),
        title: title.into(),
        status,
        p_level,
        bucket,
        order,
        deps: vec![],
        notes: String::new(),
        pr: None,
        follow_up_of: None,
        coordinator_created: false,
        related: vec![],
        effort: Default::default(),
        criterion: None,
    }
}

pub(crate) fn session(id: &str, kind: AgentKind, status: AgentStatus, now_ms: i64) -> Agent {
    Agent {
        id: agent_id(id),
        name: id.into(),
        kind,
        parent: None,
        task: None,
        worktree: None,
        status,
        status_line: String::new(),
        memory_mb: Some(210),
        cost_usd: 0.0,
        permission_mode: PermissionMode::Auto,
        context_pct: Some(0),
        progress: None,
        last_activity_ms: now_ms,
        lock: SessionLock::Headless,
        model: Some("claude-opus-5-5".into()),
        effort: Some(ReasoningEffort::High),
        subagent_tokens: 0,
        tool: None,
        driver: DriverKind::Claude,
    }
}

/// The model selector's choices (task #39): the built-in aliases as a session lists them, and
/// one extra older model with no effort levels, so the selector shows them grayed.
pub(crate) fn models() -> Vec<ModelOption> {
    let listed = |name: &str, resolved: &str, efforts: &[ReasoningEffort]| ModelOption {
        name: name.into(),
        resolved: Some(resolved.into()),
        efforts: Some(efforts.to_vec()),
        driver: DriverKind::Claude,
    };
    vec![
        listed("opus", "claude-opus-5-5", &ReasoningEffort::ALL),
        listed("sonnet", "claude-sonnet-5-5", &ReasoningEffort::ALL),
        listed("haiku", "claude-haiku-5-5", &ReasoningEffort::ALL),
        listed("fable", "claude-fable-5-2", &ReasoningEffort::ALL),
        listed(
            "claude-haiku-4-5-20251001",
            "claude-haiku-4-5-20251001",
            &[],
        ),
    ]
}

/// Reading mode's Ask for a research task: read-only, like a side chat, about the task's report.
pub(crate) fn ask(id: &str, task: TaskId, now_ms: i64) -> Agent {
    let mut ask = session(id, AgentKind::Ask, AgentStatus::Idle, now_ms);
    ask.task = Some(task);
    ask.permission_mode = PermissionMode::Manual;
    ask.model = Some("claude-sonnet-5-5".into());
    ask.memory_mb = None;
    ask
}

/// What the mock's Ask answers, whatever it is asked: cited with the seeded ids.
pub(crate) const ASK_REPLY: &str = "Speed decided it: nucleo matches a few thousand rows well \
inside a frame [F1], and its parallel matcher handled 100k items in milliseconds in the docs \
[S1]. skim was usable but heavier to set up [F2].\n\nThe open question is non-ASCII paths, \
which round 2 is checking [S2].";

/// The tool line of the mock's Ask turn.
pub(crate) const ASK_TOOLS: &str =
    "Read report.md · Read rounds/01-2026-10-30/findings/01-nucleo.md";

/// A side chat: a session with no task, running read-only (shown as manual, like the core's).
pub(crate) fn side_chat(id: &str, status: AgentStatus, now_ms: i64) -> Agent {
    let mut chat = session(id, AgentKind::SideChat, status, now_ms);
    chat.permission_mode = PermissionMode::Manual;
    chat.model = Some("claude-sonnet-5-5".into());
    chat
}

/// The chat of an idea.
pub(crate) fn idea_chat(id: IdeaId, status: AgentStatus, now_ms: i64) -> Agent {
    let mut chat = session(&idea_agent(id).0, AgentKind::Ideate, status, now_ms);
    chat.permission_mode = PermissionMode::Manual;
    chat
}

const IDEA: &str = "Undo for tasks I put away by mistake";
const IDEA_PAGE: &str = "\
**Why:** a task that is put away by mistake is gone from every list, and you only see it the next day.

**What:** what you put away in the last days is in one place, and any of it can come back.

**Example:** you put away the wrong task on Monday. On Tuesday you miss it, open what you put away, \
and bring it back. It is where it was, with its notes.

## Points

- **Decided:** it also works the next day.
- **Suggested:** things stay there for a week.
- **Unknown:** whether the work of an archived worker can come back too.

## Ruled out

- One step back right after: you notice too late.

## Not in it

- Bringing back closed goals.
";

/// An idea that is not sent.
pub(crate) fn idea(id: IdeaId, title: &str, page: &str) -> Idea {
    Idea {
        id,
        title: title.lines().next().unwrap_or_default().into(),
        file: format!("/home/you/dovetail/.dovetail/ideas/idea-{}.md", id.0).into(),
        page: page.into(),
        sent_ms: None,
        changed: false,
    }
}

/// A tangent's session (ADR 0017): read-only like a side chat, its id naming its Tangents task.
pub(crate) fn tangent(task: TaskId, status: AgentStatus, now_ms: i64) -> Agent {
    let id = tangent_agent(task);
    let mut agent = session(&id.0, AgentKind::Tangent, status, now_ms);
    agent.permission_mode = PermissionMode::Manual;
    agent.model = Some("claude-sonnet-5-5".into());
    agent
}

/// Two areas: one builds, the other is off.
fn areas(now_ms: i64) -> Vec<Area> {
    let area = |id, name: &str, path: &str, notes: &str| Area {
        id: AreaId(id),
        name: name.into(),
        paths: vec![AreaPath {
            repo: None,
            path: path.into(),
        }],
        notes: notes.into(),
        colour: id as u8 + 2,
        last_on_ms: Some(now_ms - 40 * 60_000),
        jobs: Vec::new(),
        helper: false,
    };
    let mut storage = area(
        1,
        "storage",
        "crates/dovetail-core/src/storage",
        "One thread owns the database.\nMigrations only go forward.",
    );
    storage.jobs.push(Job {
        id: JobId(1),
        area: storage.id,
        task: TaskId(4),
        build: None,
        brief: "Keep the search index in step.".into(),
        state: JobState::Running,
        stages: vec![Stage::Build, Stage::Review, Stage::Land],
        stage: Some(Stage::Build),
        branch: Some("dovetail/storage-1".into()),
        summary: String::new(),
        passed: vec![
            PassedStage {
                stage: Stage::Build,
                result: StageResult::Pass,
                why: "The index follows every write.".into(),
                page: String::new(),
                commit: None,
                at_ms: now_ms - 20 * 60_000,
            },
            PassedStage {
                stage: Stage::Review,
                result: StageResult::Back,
                why: "A deleted entry stays in the index.".into(),
                page: "`delete_entry` never touches the index.".into(),
                commit: None,
                at_ms: now_ms - 12 * 60_000,
            },
        ],
        created_ms: now_ms - 40 * 60_000,
        finished_ms: None,
    });
    let screens = area(
        2,
        "screens",
        "crates/dovetail-tui",
        "Redraw only on change.",
    );
    vec![storage, screens]
}

/// Helper `number` with its one job, and its session.
pub(crate) fn helper(
    id: AreaId,
    job: JobId,
    number: usize,
    task: TaskId,
    brief: &str,
    now_ms: i64,
) -> (Area, Agent) {
    let name = format!("Helper {number}");
    let mut agent = session(&name, AgentKind::Area, AgentStatus::SettingUp, now_ms);
    agent.id = area_agent(id);
    agent.task = Some(task);
    agent.worktree = Some(worktree(&format!("copy-{}", id.0)));
    agent.status_line = "setup: cargo fetch".into();
    let job = Job {
        id: job,
        area: id,
        task,
        build: None,
        brief: brief.into(),
        state: JobState::Running,
        stages: vec![Stage::Build, Stage::Land],
        stage: Some(Stage::Build),
        branch: Some(format!("dovetail/helper-{number}-{}", job.0)),
        summary: String::new(),
        passed: Vec::new(),
        created_ms: now_ms,
        finished_ms: None,
    };
    let area = Area {
        id,
        name,
        paths: Vec::new(),
        notes: String::new(),
        colour: (id.0 % 6) as u8,
        last_on_ms: Some(now_ms),
        jobs: vec![job],
        helper: true,
    };
    (area, agent)
}

pub(crate) fn worktree(name: &str) -> WorktreeRef {
    WorktreeRef {
        path: format!("{WORKTREES_DIR}/{name}").into(),
        branch: format!("dovetail/{name}"),
    }
}

pub(crate) fn subagent(id: &str, parent: &Agent, background: bool, now_ms: i64) -> Agent {
    Agent {
        id: agent_id(id),
        name: id.into(),
        kind: AgentKind::Subagent { background },
        parent: Some(parent.id.clone()),
        task: parent.task,
        worktree: None,
        status: AgentStatus::Working,
        status_line: String::new(),
        memory_mb: None,
        cost_usd: 0.0,
        permission_mode: parent.permission_mode,
        context_pct: None,
        progress: None,
        last_activity_ms: now_ms,
        lock: SessionLock::Headless,
        model: None,
        effort: None,
        subagent_tokens: 0,
        tool: None,
        driver: DriverKind::Claude,
    }
}

fn entry(id: u64, at_ms: i64, kind: EntryKind, text: &str) -> ConversationEntry {
    ConversationEntry {
        id: EntryId(id),
        at_ms,
        kind,
        text: text.into(),
        attachments: Vec::new(),
        effort: None,
    }
}

/// The state folder a research project's sessions run in, as the real core names it.
pub(crate) fn research_project_dir(id: &str) -> std::path::PathBuf {
    format!("/home/you/.local/share/dovetail/projects/{id}").into()
}

/// The world at time zero. Entry ids below 100 are used here; [`crate::MockCore`] counts on.
pub(crate) fn initial(now_ms: i64) -> Snapshot {
    let project = ProjectSummary {
        id: ProjectId("dovetail".into()),
        name: "Dovetail".into(),
        repo_path: PROJECT_DIR.into(),
        kind: ProjectKind::Code,
        ..ProjectSummary::default()
    };
    let other = ProjectSummary {
        id: ProjectId("notes-site".into()),
        name: "notes-site".into(),
        repo_path: "/home/you/src/notes-site".into(),
        kind: ProjectKind::Code,
        ..ProjectSummary::default()
    };
    // A research-only project: no repo, its sessions run in Dovetail's state folder for it.
    let research = ProjectSummary {
        id: ProjectId("market-sizing".into()),
        name: "Market sizing".into(),
        repo_path: research_project_dir("market-sizing"),
        kind: ProjectKind::Research,
        ..ProjectSummary::default()
    };

    let mut tasks = vec![
        task(
            1,
            "Task tree with bucket grouping",
            TaskStatus::InProgress,
            Some(PLevel::P1),
            Some(Bucket::Now),
            0,
        ),
        task(
            2,
            "Inbox keys and preview",
            TaskStatus::InProgress,
            Some(PLevel::P0),
            Some(Bucket::Now),
            1,
        ),
        task(
            3,
            "Fuzzy picker",
            TaskStatus::InProgress,
            Some(PLevel::P3),
            Some(Bucket::Now),
            2,
        ),
        task(
            4,
            "Conversation reading column",
            TaskStatus::Todo,
            Some(PLevel::P2),
            Some(Bucket::Next),
            0,
        ),
        task(
            5,
            "Quick capture parser",
            TaskStatus::Todo,
            Some(PLevel::P1),
            Some(Bucket::Next),
            1,
        ),
        task(
            6,
            "Memory caps per session",
            TaskStatus::Todo,
            Some(PLevel::P0),
            Some(Bucket::Later),
            0,
        ),
        task(
            7,
            "Map shelf",
            TaskStatus::Todo,
            Some(PLevel::P2),
            Some(Bucket::Later),
            1,
        ),
        task(
            8,
            "Check the kitty graphics fallback",
            TaskStatus::Todo,
            None,
            None,
            0,
        ),
        task(
            9,
            "Workspace skeleton",
            TaskStatus::Done,
            Some(PLevel::P1),
            Some(Bucket::Now),
            3,
        ),
        task(
            10,
            "Old spike notes",
            TaskStatus::Archived,
            Some(PLevel::P3),
            Some(Bucket::Later),
            2,
        ),
    ];
    tasks[0].pr = Some(1231);
    tasks[1].deps = vec![TaskId(9)];
    tasks[7].coordinator_created = true;
    tasks[7].follow_up_of = Some(TaskId(4));
    tasks[7].notes = "Raised while planning the reading column.".into();
    // Related both ways: the tree and the inbox keys are built side by side.
    tasks[0].related = vec![TaskId(2)];
    tasks[1].related = vec![TaskId(1)];
    // Each task in an effort, serving one of its criteria; #4 serves none (the drift flag), and
    // #8 is still Unsorted.
    for (task, effort, criterion) in [
        (1, LAYOUT_B, Some(1)),
        (3, LAYOUT_B, Some(2)),
        (4, LAYOUT_B, None),
        (9, LAYOUT_B, Some(1)),
        (2, INBOX_ANSWERS, Some(4)),
        (5, INBOX_ANSWERS, Some(5)),
        (6, SESSION_MEMORY, None),
        (7, SESSION_MEMORY, None),
        (10, SESSION_MEMORY, None),
    ] {
        let t = &mut tasks[task - 1];
        t.effort = effort;
        t.criterion = criterion.map(CriterionId);
    }

    let mut coordinator = session(
        COORDINATOR,
        AgentKind::Coordinator,
        AgentStatus::Idle,
        now_ms,
    );
    coordinator.status_line = "planning M2".into();
    coordinator.memory_mb = Some(245);
    coordinator.context_pct = Some(18);
    coordinator.cost_usd = 0.84;

    let home = session(
        dovetail_api::agent::HOME_AGENT,
        AgentKind::Home,
        AgentStatus::Idle,
        now_ms,
    );

    let mut tree = session("tree-view", AgentKind::Slice, AgentStatus::Working, now_ms);
    tree.task = Some(TaskId(1));
    tree.worktree = Some(worktree("tree-view"));
    tree.status_line = "grouping tasks by bucket".into();
    tree.memory_mb = Some(232);
    tree.context_pct = Some(34);
    tree.cost_usd = 0.41;

    let mut inbox_keys = session(
        "inbox-keys",
        AgentKind::Slice,
        AgentStatus::NeedsYou,
        now_ms,
    );
    inbox_keys.task = Some(TaskId(2));
    inbox_keys.worktree = Some(worktree("inbox-keys"));
    inbox_keys.status_line = "wiring y/A/d/D".into();
    inbox_keys.memory_mb = Some(218);
    inbox_keys.context_pct = Some(52);
    inbox_keys.cost_usd = 0.66;
    inbox_keys.permission_mode = PermissionMode::AcceptEdits;

    let mut storage = session("storage", AgentKind::Area, AgentStatus::Working, now_ms);
    storage.id = area_agent(AreaId(1));
    storage.task = Some(TaskId(4));
    storage.worktree = Some(worktree("copy-1"));
    storage.status_line = "fixing what the review found".into();

    let mut picker = session("picker", AgentKind::Slice, AgentStatus::SettingUp, now_ms);
    picker.task = Some(TaskId(3));
    picker.worktree = Some(worktree("picker"));
    picker.status_line = "setup: cargo fetch".into();
    picker.memory_mb = Some(190);

    // `--mock` seeds a side chat, so the side panel (`<leader>?`) has one to show.
    let mut side = side_chat("side-1", AgentStatus::Idle, now_ms);
    side.cost_usd = 0.03;
    // And a tangent's session (ADR 0017), the first of the two seeded tangents.
    let mut tangent = tangent(TaskId(1), AgentStatus::Idle, now_ms);
    tangent.cost_usd = 0.04;
    let (tangents, _) = crate::tangents::seeded(now_ms);

    let mut explore = subagent("explore-keymap", &tree, false, now_ms);
    explore.status_line = "reading keymap.rs".into();
    explore.cost_usd = 0.05;

    let inbox = vec![
        InboxItem {
            options: Vec::new(),
            round: None,
            title: None,
            id: InboxId(1),
            agent: agent_id("inbox-keys"),
            at_ms: now_ms - 40_000,
            kind: InboxKind::Permission {
                tool: "Bash".into(),
                input: json!({"command": "cargo test -p dovetail-tui", "description": "Run the TUI tests"}),
                reason: Some("acceptEdits mode asks before shell commands".into()),
                suggestions: vec![RuleSuggestion {
                    label: "Bash(cargo test:*)".into(),
                    raw: json!({"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "cargo test:*"}], "behavior": "allow", "destination": "session"}),
                }],
            },
        },
        InboxItem {
            options: Vec::new(),
            round: None,
            title: None,
            id: InboxId(2),
            agent: agent_id(COORDINATOR),
            at_ms: now_ms - 90_000,
            kind: InboxKind::FinishedTurn {
                preview: "M2 splits into three slices: tree view, inbox keys and the picker."
                    .into(),
            },
        },
        // The morning's item (ADR 0017): the two seeded tangents wait for triage.
        InboxItem {
            options: Vec::new(),
            round: None,
            title: None,
            id: InboxId(3),
            agent: agent_id(COORDINATOR),
            at_ms: now_ms - 120_000,
            kind: InboxKind::NewTangents { count: 2 },
        },
    ];

    let conversations = BTreeMap::from([
        (
            agent_id(COORDINATOR),
            ConversationTail {
                entries: vec![
                    entry(
                        1,
                        now_ms - 120_000,
                        EntryKind::User,
                        "Plan M2 from docs/implementation-plan.md as the slices it lists.",
                    ),
                    entry(
                        2,
                        now_ms - 110_000,
                        EntryKind::ToolSummary,
                        "Read docs/implementation-plan.md · Read AGENTS.md · Grep \"Layout B\"",
                    ),
                    entry(3, now_ms - 90_000, EntryKind::Assistant, COORDINATOR_PLAN),
                ],
                has_more: true,
            },
        ),
        (
            agent_id("tree-view"),
            ConversationTail {
                entries: vec![
                    entry(
                        4,
                        now_ms - 80_000,
                        EntryKind::User,
                        "Build the task tree: Unsorted, Now, Next, Later, Done, with P-levels and the mismatch marker.",
                    ),
                    entry(
                        5,
                        now_ms - 70_000,
                        EntryKind::Assistant,
                        "Starting with the grouping, then the keys. I'll keep the coordinator row pinned at the top.",
                    ),
                    entry(
                        6,
                        now_ms - 60_000,
                        EntryKind::ToolSummary,
                        "Read buffers/tree.rs · Edit buffers/tree.rs · Bash cargo test",
                    ),
                ],
                has_more: false,
            },
        ),
        (
            agent_id("inbox-keys"),
            ConversationTail {
                entries: vec![
                    entry(
                        7,
                        now_ms - 50_000,
                        EntryKind::User,
                        "Wire the inbox keys y A d D r x and Enter.",
                    ),
                    entry(
                        8,
                        now_ms - 45_000,
                        EntryKind::Assistant,
                        "The keys are in. I'd like to run the TUI tests next.",
                    ),
                ],
                has_more: false,
            },
        ),
        (
            idea_agent(IdeaId(1)),
            ConversationTail {
                entries: vec![
                    entry(15, now_ms - 300_000, EntryKind::User, IDEA),
                    entry(
                        16,
                        now_ms - 290_000,
                        EntryKind::Assistant,
                        "What happened the last time you missed it? I would like to know whether \
                         this is about mistakes, or about changing your mind later.",
                    ),
                    entry(
                        17,
                        now_ms - 200_000,
                        EntryKind::User,
                        "I archived the wrong task and only saw it the next day.",
                    ),
                    entry(
                        18,
                        now_ms - 190_000,
                        EntryKind::Assistant,
                        "Then one step back right after is not enough. I would keep what you put \
                         away for some days, and let you bring any of it back. It is on the page \
                         as suggested: is a week long enough for you?",
                    ),
                ],
                has_more: false,
            },
        ),
        (
            agent_id("side-1"),
            ConversationTail {
                entries: vec![
                    entry(
                        9,
                        now_ms - 35_000,
                        EntryKind::User,
                        "Why does the reducer refuse an event with a gap in seq?",
                    ),
                    entry(
                        10,
                        now_ms - 34_000,
                        EntryKind::ToolSummary,
                        "Read crates/dovetail-api/src/apply.rs",
                    ),
                    entry(11, now_ms - 30_000, EntryKind::Assistant, SIDE_ANSWER),
                ],
                has_more: false,
            },
        ),
        (
            tangent_agent(TaskId(1)),
            ConversationTail {
                entries: vec![
                    entry(
                        12,
                        now_ms - 25_000,
                        EntryKind::User,
                        crate::tangents::QUESTION,
                    ),
                    entry(
                        13,
                        now_ms - 24_000,
                        EntryKind::ToolSummary,
                        "WebFetch sw.kovidgoyal.net · WebSearch \"sixel graphics terminal\"",
                    ),
                    entry(
                        14,
                        now_ms - 20_000,
                        EntryKind::Assistant,
                        crate::tangents::ANSWER,
                    ),
                ],
                has_more: false,
            },
        ),
    ]);

    let list = TodoListId("tree-view".into());
    let todo = |id: &str, subject: &str, status| TodoItem {
        list: list.clone(),
        id: id.into(),
        subject: subject.into(),
        status,
        blocked_by: vec![],
        created_by: Some(agent_id("tree-view")),
    };
    let todos = vec![
        todo("1", "Group tasks by bucket", TodoStatus::Completed),
        todo(
            "2",
            "Sort by P-level within a bucket",
            TodoStatus::InProgress,
        ),
        todo(
            "3",
            "Mark P-level and bucket mismatches",
            TodoStatus::Pending,
        ),
        todo("4", "Fold Done into one row", TodoStatus::Pending),
    ];

    let activity = vec![
        ActivityItem {
            id: 1,
            at_ms: now_ms - 100_000,
            agent: Some(agent_id("tree-view")),
            kind: ActivityKind::Pr,
            text: "opened #1231 Task tree with bucket grouping".into(),
        },
        ActivityItem {
            id: 2,
            at_ms: now_ms - 30_000,
            agent: Some(agent_id("tree-view")),
            kind: ActivityKind::Ci,
            text: "#1231 CI passed".into(),
        },
    ];
    let messages = vec![AgentMessage {
        id: 1,
        at_ms: now_ms - 85_000,
        from: agent_id(COORDINATOR),
        to: agent_id("tree-view"),
        text: "Keep the keymap table data-like; inbox-keys builds on it.".into(),
    }];

    let mut snapshot = Snapshot {
        seq: 0,
        now_ms,
        project: Some(project.clone()),
        projects: vec![project, other, research, crate::tangents::project()],
        efforts: efforts(),
        areas: areas(now_ms),
        ideas: vec![idea(IdeaId(1), IDEA, IDEA_PAGE)],
        // Nor blocks or cards (ADR 0025): the terminal UI shows none.
        blocks: Vec::new(),
        cards: Vec::new(),
        card_links: Vec::new(),
        // Nor previews or variants (ADR 0026).
        previews: Vec::new(),
        variants: Vec::new(),
        effort_limit: 4,
        to_try_limit: 5,
        sizes: sizes(),
        trying: None,
        can_try: false,
        reading_width: 0,
        // What Home lists besides the open project: one waiting item in `notes-site`.
        cross_project_needs_you: vec![CrossProjectNeedsYou {
            project_id: ProjectId("notes-site".into()),
            project_name: "notes-site".into(),
            kind: CrossProjectNeedsYouKind::Inbox,
            summary: "permission: run `npm test`".into(),
            at_ms: now_ms - 12 * 60_000,
        }],
        started_at_home: false,
        tasks,
        agents: vec![
            coordinator,
            tree,
            inbox_keys,
            picker,
            storage,
            explore,
            side,
            idea_chat(IdeaId(1), AgentStatus::Idle, now_ms),
            tangent,
            // The Home greeter: always there, idle until the first message in Home.
            home,
        ],
        todos,
        inbox,
        activity,
        messages,
        conversations,
        totals: Totals::default(),
        warnings: vec![],
        decisions: decisions(now_ms),
        usage: usage(now_ms, 0.34),
        profile: Some("maveron".into()),
        account: None,
        home_profile: None,
        home_account: None,
        agy_usage: None,
        // Like the core: empty until the worktree view asks for a refresh.
        worktrees: vec![],
        commands: BTreeMap::from([(agent_id(COORDINATOR), commands())]),
        models: models(),
        // No in-flight handoff at start.
        journal: None,
        upgrade_building: false,
        research: vec![crate::research::seeded(now_ms).summary],
        tangents,
    };
    snapshot.totals = totals_of(&snapshot);
    snapshot
}

const LAYOUT_B: EffortId = EffortId(2);
const INBOX_ANSWERS: EffortId = EffortId(3);
const SESSION_MEMORY: EffortId = EffortId(4);

/// The seeded efforts: Unsorted, as every project has, then three lines of work in different
/// states: criteria met, claimed and open; criteria all open; and research with none yet.
fn efforts() -> Vec<Effort> {
    let criterion =
        |id: i64, effort: EffortId, text: &str, state, evidence: Option<&str>| Criterion {
            claim_title: None,
            claimed_ms: None,
            id: CriterionId(id),
            effort,
            text: text.into(),
            state,
            evidence: evidence.map(str::to_owned),
        };
    let effort = |id: EffortId, name: &str, kind, goal: &str, criteria| Effort {
        id,
        name: name.into(),
        kind,
        question_or_goal: goal.into(),
        status: EffortStatus::Open,
        where_was_i: WhereWasI::default(),
        criteria,
        build: None,
    };
    vec![
        effort(
            UNSORTED_EFFORT,
            UNSORTED_EFFORT_NAME,
            EffortKind::Cleanup,
            "Tasks not sorted into an effort yet",
            vec![],
        ),
        Effort {
            where_was_i: WhereWasI {
                last_done: "Bucket grouping merged (PR #1231)".into(),
                waits_on_you: "Approve the claimed criterion".into(),
                next_step: "Fuzzy picker over tasks and agents".into(),
            },
            ..effort(
                LAYOUT_B,
                "layout-b",
                EffortKind::Feature,
                "Conversation, inbox and task tree on one screen",
                vec![
                    criterion(
                        1,
                        LAYOUT_B,
                        "Tasks group by bucket",
                        CriterionState::Met,
                        Some("PR #1231"),
                    ),
                    criterion(
                        2,
                        LAYOUT_B,
                        "Any task or agent is two keys away",
                        CriterionState::Claimed,
                        Some("picker demo"),
                    ),
                    criterion(
                        3,
                        LAYOUT_B,
                        "Long replies stay readable",
                        CriterionState::Open,
                        None,
                    ),
                ],
            )
        },
        effort(
            INBOX_ANSWERS,
            "inbox-answers",
            EffortKind::Feature,
            "Answer every permission request and question from the keyboard",
            vec![
                criterion(
                    4,
                    INBOX_ANSWERS,
                    "y A d D r x answer an item",
                    CriterionState::Open,
                    None,
                ),
                criterion(
                    5,
                    INBOX_ANSWERS,
                    "A task can be captured in one line",
                    CriterionState::Open,
                    None,
                ),
            ],
        ),
        effort(
            SESSION_MEMORY,
            "session-memory",
            EffortKind::Research,
            "Which memory cap keeps six sessions under 16 GB?",
            vec![],
        ),
    ]
}

/// The seeded side chat's answer.
const SIDE_ANSWER: &str = "A gap means an event was lost, so the UI's copy may differ from the \
core's. `apply` returns `Gap` instead of guessing, and the UI asks for a resync \
(`crates/dovetail-api/src/apply.rs`).\n\nNothing is applied until the new snapshot arrives.";

/// What the coordinator lists for `/` completion: a few built-ins and skills.
fn commands() -> Vec<SlashCommand> {
    [
        (
            "compact",
            "Clear conversation history but keep a summary in context",
            "<instructions>",
        ),
        (
            "code-review",
            "Review the changes since a fixed point along two axes",
            "",
        ),
        ("context", "Show what fills the context window", ""),
        ("grilling", "Grill the user relentlessly about a plan", ""),
    ]
    .into_iter()
    .map(|(name, description, hint)| SlashCommand {
        name: name.into(),
        description: description.into(),
        argument_hint: hint.into(),
    })
    .collect()
}

/// Files the mock lists for `@` completion: the session's tree (`dir: None`) or one directory.
pub(crate) fn paths(dir: Option<&str>) -> Vec<String> {
    match dir {
        None => [
            "Cargo.toml",
            "README.md",
            "crates/dovetail-tui/src/app.rs",
            "docs/design.md",
        ]
        .map(String::from)
        .to_vec(),
        Some(_) => ["notes.md", "projects/"].map(String::from).to_vec(),
    }
}

/// Sample changes for a worker's page: each kind of change, and each reason for no lines.
pub(crate) fn worktree_changes() -> WorktreeDiff {
    let line = |kind: LineKind, text: &str| DiffLine {
        kind,
        text: text.to_owned(),
        cut: false,
    };
    let hunk = |old_start, new_start, lines| Hunk {
        old_start,
        new_start,
        lines,
    };
    let file = |path: &str, kind, added, removed, content| FileChange {
        path: path.to_owned(),
        old_path: None,
        kind,
        added,
        removed,
        content,
    };
    let text = |hunks| FileContent::Lines { hunks, cut: false };
    use LineKind::{Added, Context, Removed};
    let changed = vec![
        hunk(
            12,
            12,
            vec![
                line(Context, "fn visible_rows(&self) -> Vec<Row> {"),
                line(Removed, "    self.rows.clone()"),
                line(Added, "    let open = self.open_folders();"),
                line(
                    Added,
                    "    self.rows.iter().filter(|r| open.has(r)).collect()",
                ),
                line(Context, "}"),
            ],
        ),
        hunk(
            80,
            81,
            vec![
                line(Context, ""),
                line(Added, "/// Folds every folder but the current one."),
                line(Added, "fn fold_others(&mut self) {}"),
            ],
        ),
    ];
    let mut renamed = file("src/tree/keys.rs", ChangeKind::Renamed, 0, 0, text(vec![]));
    renamed.old_path = Some("src/keys.rs".to_owned());
    let new = vec![line(Added, "# Tree view"), line(Added, "`za` folds.")];
    let gone = vec![line(Removed, "// replaced by the tree view")];
    let files = vec![
        file(
            "src/tree/view.rs",
            ChangeKind::Modified,
            4,
            1,
            text(changed),
        ),
        renamed,
        file(
            "docs/tree.md",
            ChangeKind::Added,
            2,
            0,
            text(vec![hunk(0, 1, new)]),
        ),
        file(
            "src/list.rs",
            ChangeKind::Deleted,
            0,
            1,
            text(vec![hunk(1, 0, gone)]),
        ),
        file(
            "docs/tree.png",
            ChangeKind::Added,
            0,
            0,
            FileContent::Binary,
        ),
        file(
            "tests/big.json",
            ChangeKind::Modified,
            0,
            0,
            FileContent::TooLarge,
        ),
    ];
    WorktreeDiff {
        base: "main".to_owned(),
        files,
        files_omitted: 0,
        added: 6,
        removed: 2,
    }
}

/// Plausible worktree-view data for slice `agent` with worktree `wt`: the seeded slices each
/// show a different case (an open PR with work in progress, behind main with no PR, a failed
/// setup whose PR lookup failed); any other slice is fresh.
pub(crate) fn worktree_info(agent: &Agent, wt: &WorktreeRef, now_ms: i64) -> WorktreeInfo {
    let pr = |number: u32, state: PrState| {
        PrLookup::Found(PullRequest {
            number,
            state,
            url: format!("https://github.com/you/dovetail/pull/{number}"),
        })
    };
    let (sync, changes, unpushed, pr, setup) = match agent.name.as_str() {
        "tree-view" => (
            (3, 0, Some(0)),
            Changes {
                staged: 1,
                unstaged: 2,
                untracked: 1,
                conflicted: 0,
            },
            1,
            pr(1231, PrState::Open),
            WorktreeSetup::Done,
        ),
        "inbox-keys" => (
            (1, 4, Some(2)),
            Changes::default(),
            1,
            PrLookup::None,
            WorktreeSetup::Done,
        ),
        "picker" => (
            (0, 0, None),
            Changes {
                untracked: 3,
                ..Changes::default()
            },
            0,
            PrLookup::Unknown {
                reason: "gh is not installed".into(),
            },
            WorktreeSetup::Failed {
                error: Some("`cargo fetch` exited with exit status: 101".into()),
            },
        ),
        _ => (
            (0, 0, Some(0)),
            Changes::default(),
            0,
            PrLookup::None,
            WorktreeSetup::Done,
        ),
    };
    WorktreeInfo {
        agent: agent.id.clone(),
        path: wt.path.clone(),
        branch: wt.branch.clone(),
        base: "main".into(),
        sync: Some(SyncState {
            ahead: sync.0,
            behind: sync.1,
            behind_origin: sync.2,
        }),
        changes: Some(changes),
        unpushed: Some(unpushed),
        pr,
        setup,
        checked_ms: now_ms,
    }
}

/// Plausible usage limits: the 5-hour window `five_hour` used and resetting in about 2 h 20 m,
/// the week 18 % used and resetting in 3 days.
pub(crate) fn usage(now_ms: i64, five_hour: f64) -> UsageLimits {
    UsageLimits {
        five_hour: Some(UsageWindow {
            utilization: five_hour,
            resets_at_ms: Some(now_ms + (2 * 3_600 + 20 * 60) * 1_000),
            status: UsageStatus::Allowed,
        }),
        seven_day: Some(UsageWindow {
            utilization: 0.18,
            resets_at_ms: Some(now_ms + 3 * 86_400_000),
            status: UsageStatus::Allowed,
        }),
    }
}

/// Rounds a dollar amount to whole cents.
pub(crate) fn round_cents(usd: f64) -> f64 {
    (usd * 100.0).round() / 100.0
}

/// Totals as the core would compute them.
pub(crate) fn totals_of(state: &Snapshot) -> Totals {
    Totals {
        memory_mb: state.agents.iter().filter_map(|a| a.memory_mb).sum(),
        needs_you: state.inbox.len() as u32,
        cost_usd: round_cents(state.agents.iter().map(|a| a.cost_usd).sum()),
    }
}

const COORDINATOR_PLAN: &str = "## M2 plan\n\nM2 splits into **three slices**:\n\n1. `tree-view` — grouping, P-levels and the *mismatch marker*\n2. `inbox-keys` — `y A d D r x` and the preview\n3. `picker` — the shared picker component\n\nThe keymap table lands first, so the other two build on it.";

/// Replies the mock streams, in markdown.
pub(crate) const REPLIES: &[&str] = &[
    "Grouping works. Each bucket sorts by **P-level**, then by `order`.\n\n- `Now` starts expanded\n- `Later` shows a count\n- `Done` folds into one row\n\nNext I'll add the *mismatch marker*.",
    "## Findings\n\nThe redraw only happens when the **dirty flag** is set. Streaming is coalesced to about 30 fps.\n\n```rust\nif app.dirty {\n    terminal.draw(|f| ui::render(f, &app))?;\n    app.dirty = false;\n}\n```\n\nIdle CPU stays near zero.",
    "Tests pass: `cargo test -p dovetail-tui` reports **41 passed**. I'll push the branch and open the PR.",
    "I hit a snag: the keymap needs a *pending sequence* state for `gg` and `dd`.\n\n1. Store the keys typed so far\n2. Resolve on each key, or on the **1000 ms** timeout\n3. Fall back to the single-key action\n\nThis also leaves room for which-key later.",
    "Done. The inbox preview shows the full tool input, and `Enter` opens the agent's conversation.",
    "Rebased on `main`. One conflict in `theme.rs`, resolved by keeping both colour names.",
    "**Two things differ** from the brief, both in `crates/dovetail-tui/src/keymap.rs`.\n\n| Key | Brief | Built |\n| --- | --- | --- |\n| `h` | focus left | returns to the last left region |\n| `Ctrl-j` | unbound | next region in the column |\n\n> `j` and `k` never leave a list; that is the rule behind both rows.\n\n- keys stay in *one* table\n  - movement is global\n  - actions are buffer-local\n- the picker comes next",
];

/// Status lines the mock reports for slices.
pub(crate) const STATUS_LINES: &[&str] = &[
    "running cargo test",
    "reading the UI brief",
    "editing buffers/tree.rs",
    "fixing a clippy warning",
    "writing snapshot tests",
    "waiting for CI",
    "rebasing on main",
];

/// Tool uses the mock asks permission for: tool name and input.
pub(crate) fn permission_input(n: u64) -> (&'static str, serde_json::Value) {
    match n % 4 {
        0 => (
            "Bash",
            json!({"command": "cargo clippy --workspace --all-targets", "description": "Lint"}),
        ),
        1 => (
            "Edit",
            json!({"file_path": "crates/dovetail-tui/src/keymap.rs", "old_string": "Esc", "new_string": "Escape"}),
        ),
        2 => (
            "WebFetch",
            json!({"url": "https://docs.rs/ratatui/latest/ratatui/", "prompt": "List the layout constraints"}),
        ),
        _ => (
            "Bash",
            json!({"command": "gh pr create --fill", "description": "Open the PR"}),
        ),
    }
}

/// One question of the sample round.
pub(crate) struct SampleQuestion {
    pub(crate) title: &'static str,
    pub(crate) text: &'static str,
    /// Label, one line of why, and how it was added; the first is the recommended one.
    pub(crate) options: &'static [(&'static str, &'static str, Option<OptionMark>)],
}

/// A round of questions, as a coordinator asks before it builds something.
pub(crate) const ROUND: &[SampleQuestion] = &[
    SampleQuestion {
        title: "One tag at a time, or several?",
        text: "Should the tag filter take one tag at a time, or several?",
        options: &[
            ("One", "simplest, and it covers what you described", None),
            (
                "Several",
                "narrows further, with one more key to learn",
                None,
            ),
        ],
    },
    SampleQuestion {
        title: "Where do the tags show?",
        text: "Where should a task's tags show in the tree?",
        options: &[
            ("Behind the title", "seen without opening the task", None),
            ("Only in the detail", "keeps the rows short", None),
            (
                "In their own column",
                "lines them up, and costs width",
                Some(OptionMark::New),
            ),
        ],
    },
    SampleQuestion {
        title: "Keep the filter after a restart?",
        text: "Should Dovetail keep the filter you set when it starts again?",
        options: &[
            ("Start unfiltered", "nothing is hidden by surprise", None),
            ("Keep it", "you carry on where you were", None),
        ],
    },
];

/// Questions the mock asks with `core_ask_user`.
pub(crate) const QUESTIONS: &[&str] = &[
    "Should Done tasks fold into one row, or show the last three?",
    "Which colour should the mismatch marker use: amber or the dim accent?",
    "The picker preview needs 40 columns. Is that OK on narrow terminals?",
];

/// The starting decision log: one entry superseded by a later one, both on the tree task.
fn decisions(now_ms: i64) -> Vec<Decision> {
    let first = Decision {
        id: DecisionId(1),
        task: TaskId(1),
        at_ms: now_ms - 3_600_000,
        by: DecisionAuthor::Agent(agent_id(COORDINATOR)),
        text: "Sort every bucket by P-level".into(),
        why: Some("The brief says so.".into()),
        alternatives: vec![],
        supersedes: None,
        evidence: Vec::new(),
    };
    let second = Decision {
        id: DecisionId(2),
        task: TaskId(1),
        at_ms: now_ms - 1_800_000,
        by: DecisionAuthor::User,
        text: "Now keeps your own order; the other buckets sort by P-level".into(),
        why: Some("J and K reorder Now, which a P-level sort would undo.".into()),
        alternatives: vec![
            Alternative {
                option: "P-level everywhere".into(),
                why_not: Some("J and K would do nothing in Now".into()),
            },
            Alternative {
                option: "Own order everywhere".into(),
                why_not: None,
            },
        ],
        supersedes: Some(DecisionId(1)),
        evidence: Vec::new(),
    };
    // Accepted from the coordinator's research proposal on the fuzzy-matcher research (#3).
    let third = Decision {
        id: DecisionId(3),
        task: TaskId(3),
        at_ms: now_ms - 900_000,
        by: DecisionAuthor::User,
        text: "Use nucleo for the picker".into(),
        why: Some("Fast on a few thousand rows and maintained by the Helix authors.".into()),
        alternatives: vec![Alternative {
            option: "skim".into(),
            why_not: Some("heavier to set up".into()),
        }],
        supersedes: None,
        evidence: vec![
            Evidence::Finding(FindingId(1)),
            Evidence::Source(SourceId(2)),
        ],
    };
    vec![first, second, third]
}

/// Decisions the coordinator logs as the mock runs.
pub(crate) const DECISIONS: &[(&str, &str, &str)] = &[
    (
        "Keep the keymap a constant table",
        "It becomes TOML in v1.1 without a rewrite.",
        "Build bindings in code",
    ),
    (
        "One picker component for both pickers",
        "The brief asks for one.",
        "A separate switcher widget",
    ),
    (
        "Overlays read INSERT",
        "They take typed text.",
        "A fourth mode",
    ),
];

/// Background subagent descriptions.
pub(crate) const SUBAGENT_TASKS: &[&str] = &[
    "find every use of Region::Left",
    "check the crossterm 0.29 changelog",
    "list keys the brief leaves unbound",
];

/// Follow-up task titles the coordinator files.
pub(crate) const FOLLOW_UPS: &[&str] = &[
    "rename the sequence-timeout constant",
    "check kitty with a 200-column pane",
    "decide whether questions beep",
    "trim the preview in the switcher",
];

/// Tools a subagent reports using.
pub(crate) const TOOLS: &[&str] = &["Read", "Grep", "Glob", "Bash", "WebFetch"];

/// Messages between agents.
pub(crate) const MESSAGES: &[&str] = &[
    "The keymap table is merged; rebase when you can.",
    "I need the Action enum to have an InboxAllowAlways variant.",
    "Hold off on theme.rs, I'm renaming the colours.",
    "PR is up for review.",
];

/// The servers the mock's `/mcp` menu lists: one of each status and transport that matters.
pub(crate) fn mcp_servers() -> Vec<McpServer> {
    let tool = |name: &str, read_only, destructive| McpTool {
        name: name.into(),
        read_only,
        destructive,
    };
    let server = |name: &str, status, transport: &str, target: &str| McpServer {
        name: name.into(),
        status,
        error: None,
        server_info: None,
        transport: transport.into(),
        target: target.into(),
        scope: "dynamic".into(),
        tools: Vec::new(),
    };
    vec![
        McpServer {
            server_info: Some("dovetail 0.1".into()),
            tools: vec![
                tool("report_status", false, false),
                tool("log_decision", false, false),
            ],
            ..server("dovetail", McpStatus::Connected, "stdio", "dovetail mcp")
        },
        McpServer {
            error: Some("ENOENT: no such file or directory, posix_spawn '/nonexistent'".into()),
            ..server("broken", McpStatus::Failed, "stdio", "/nonexistent --serve")
        },
        McpServer {
            scope: "claudeai".into(),
            ..server(
                "claude.ai Google Calendar",
                McpStatus::NeedsAuth,
                "claudeai-proxy",
                "https://mcp.example/calendar",
            )
        },
        McpServer {
            server_info: Some("docs 2.1".into()),
            scope: "claudeai".into(),
            tools: vec![
                tool("read", true, false),
                tool("update", false, false),
                tool("delete", false, true),
            ],
            ..server(
                "claude.ai Docs",
                McpStatus::Connected,
                "claudeai-proxy",
                "https://mcp.example/docs",
            )
        },
        server(
            "wiki",
            McpStatus::NeedsAuth,
            "http",
            "https://wiki.example/mcp",
        ),
        server(
            "scratch",
            McpStatus::Disabled,
            "stdio",
            "python3 scratch.py",
        ),
    ]
}

/// The standard sizes, and one the user added.
fn sizes() -> Vec<SizeStages> {
    let mut sizes = SizeStages::standard();
    let words = OwnStage {
        name: "check-words".into(),
        who: StageWho::Reviewer,
        prompt: "check-words.md".into(),
    };
    sizes.push(SizeStages {
        size: JobSize::named("docs"),
        stages: vec![Stage::Build, Stage::Own(words), Stage::Land],
        planned: false,
        tried: false,
        try_first: None,
    });
    sizes
}
