//! What the picker lists and previews: Dovetail's agents for the switcher (`<leader>ss`), and
//! tasks, agents and inbox items for the everything picker (`<leader><leader>`).

use std::cmp::Reverse;
use std::collections::HashSet;

use dovetail_api::{
    Snapshot,
    activity::inbox::{InboxId, InboxItem, InboxKind, numbered_options},
    agents::agent::{Agent, AgentId, AgentKind, AgentStatus, SlashCommand},
    agents::tangent::TANGENTS_PROJECT,
    tracking::effort::{
        CriterionState, EffortId, EffortStatus, UNSORTED_EFFORT, UNSORTED_EFFORT_NAME,
    },
    tracking::project::{ProjectId, ProjectKind, ProjectSummary},
    tracking::task::{TaskId, TaskStatus},
};
use jiff::tz::TimeZone;
use ratatui::text::{Line, Span};

use super::picker::PickerItem;
use crate::buffers::task_detail;
use crate::buffers::{bucket_label, status_glyph, status_word};
use crate::fmt;
use crate::input::slash;
use crate::render::transcript::{self, Cache};
use crate::theme::Theme;

/// What a switcher / finder picker row opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchKey {
    /// An agent.
    Agent(AgentId),
    /// A task.
    Task(TaskId),
    /// An inbox item.
    Inbox(InboxId),
    /// A slash command or skill, by name.
    Command(String),
    /// A registered project (the project switcher / browser).
    Project(ProjectId),
    /// An effort (e.g. moving a task to another effort).
    Effort(EffortId),
}

/// Agents in switcher order: those that need you first, then the most recently active, each
/// session followed by its subagents. Returns the agent and its indent.
pub fn agent_order(snap: &Snapshot) -> Vec<(&Agent, usize)> {
    let waiting: HashSet<&AgentId> = snap.inbox.iter().map(|i| &i.agent).collect();
    let needs = |a: &Agent| waiting.contains(&a.id) || a.status == AgentStatus::NeedsYou;
    let known = |id: &AgentId| snap.agents.iter().any(|a| &a.id == id);
    let mut tops: Vec<&Agent> = snap
        .agents
        .iter()
        .filter(|a| a.parent.as_ref().is_none_or(|p| !known(p)))
        // Reading mode's Ask lives in its column only (ADR 0018).
        .filter(|a| a.kind != AgentKind::Ask)
        .collect();
    tops.sort_by_key(|a| (!needs(a), Reverse(a.last_activity_ms)));
    let mut out = Vec::new();
    for top in tops {
        push_with_children(snap, top, 0, &mut out);
    }
    out
}

fn push_with_children<'a>(
    snap: &'a Snapshot,
    agent: &'a Agent,
    depth: usize,
    out: &mut Vec<(&'a Agent, usize)>,
) {
    out.push((agent, depth));
    let mut children: Vec<&Agent> = snap
        .agents
        .iter()
        .filter(|a| a.parent.as_ref() == Some(&agent.id))
        .collect();
    children.sort_by_key(|a| Reverse(a.last_activity_ms));
    for child in children {
        push_with_children(snap, child, depth + 1, out);
    }
}

/// The branch an agent works on: its own, or its parent session's.
fn branch_of<'a>(snap: &'a Snapshot, agent: &'a Agent) -> Option<&'a str> {
    agent
        .worktree
        .as_ref()
        .or_else(|| {
            let parent = agent.parent.as_ref()?;
            snap.agents
                .iter()
                .find(|a| &a.id == parent)?
                .worktree
                .as_ref()
        })
        .map(|w| w.branch.as_str())
}

/// Rows for the agent switcher.
pub fn agent_items(snap: &Snapshot, now_ms: i64, theme: &Theme) -> Vec<PickerItem<SwitchKey>> {
    agent_order(snap)
        .into_iter()
        .map(|(agent, depth)| {
            let (glyph, color) = status_glyph(agent.status, theme);
            let branch = branch_of(snap, agent).unwrap_or("");
            let task = agent
                .task
                .and_then(|id| snap.tasks.iter().find(|t| t.id == id))
                .map_or("", |t| t.title.as_str());
            let age = fmt::ago(now_ms, agent.last_activity_ms);
            PickerItem {
                key: SwitchKey::Agent(agent.id.clone()),
                label: agent.name.clone(),
                haystack: format!("{} {branch} {task}", agent.name),
                detail: if branch.is_empty() {
                    age
                } else {
                    format!("{branch}  {age}")
                },
                glyph,
                color,
                depth,
                section: "Agents",
            }
        })
        .collect()
}

/// The glyph that marks a command Dovetail answers itself; Claude Code's rows show `/`.
const DOVETAIL_GLYPH: &str = "◆";

/// One slash command or skill as the picker shows it.
struct CommandEntry {
    name: String,
    description: String,
    /// Argument hint, empty for none.
    hint: String,
    /// Dovetail answers it itself.
    dovetail: bool,
}

/// Dovetail's own commands first, then the session's, minus any Dovetail answers itself (so the
/// user's `handoff` skill and Claude Code's `/model` are hidden). The one merge the picker's
/// rows and preview both read.
fn merged_commands<'a>(commands: impl IntoIterator<Item = &'a SlashCommand>) -> Vec<CommandEntry> {
    let own = slash::DOVETAIL_SLASH
        .iter()
        .map(|(name, description, hint)| CommandEntry {
            name: name.to_string(),
            description: description.to_string(),
            hint: hint.to_string(),
            dovetail: true,
        });
    let theirs = commands
        .into_iter()
        .filter(|c| !slash::is_dovetail(&c.name))
        .map(|c| CommandEntry {
            name: c.name.clone(),
            description: c.description.clone(),
            hint: c.argument_hint.clone(),
            dovetail: false,
        });
    own.chain(theirs).collect()
}

/// `text`, then the argument `hint` after it when there is one.
fn with_hint(text: &str, hint: &str) -> String {
    if hint.is_empty() {
        text.to_owned()
    } else {
        format!("{text} {hint}")
    }
}

/// Slash command and skill rows (see [`merged_commands`]); Dovetail's are marked.
pub fn command_items(commands: &[SlashCommand], theme: &Theme) -> Vec<PickerItem<SwitchKey>> {
    merged_commands(commands)
        .into_iter()
        .map(|c| PickerItem {
            haystack: format!("{} {}", c.name, c.description),
            label: format!("/{}", c.name),
            detail: if c.dovetail {
                with_hint("Dovetail", &c.hint)
            } else {
                c.hint
            },
            key: SwitchKey::Command(c.name),
            glyph: if c.dovetail { DOVETAIL_GLYPH } else { "/" },
            color: if c.dovetail { theme.focus } else { theme.dim },
            depth: 0,
            section: if c.dovetail {
                "Dovetail"
            } else {
                "Commands and skills"
            },
        })
        .collect()
}

/// Task rows, in the order the tree shows them (Done last).
pub fn task_items(snap: &Snapshot, theme: &Theme) -> Vec<PickerItem<SwitchKey>> {
    let mut tasks: Vec<_> = snap
        .tasks
        .iter()
        .filter(|t| t.status != TaskStatus::Archived)
        .collect();
    tasks.sort_by_key(|t| {
        (
            t.status == TaskStatus::Done,
            t.bucket.is_none(),
            t.bucket,
            t.order,
            t.id,
        )
    });
    tasks
        .into_iter()
        .map(|t| {
            let (glyph, color) = match t.status {
                TaskStatus::Done => ("✓", theme.ok),
                TaskStatus::InProgress => ("◐", theme.working),
                _ => ("○", theme.dim),
            };
            let p = t.p_level.map_or("", crate::buffers::p_label);
            PickerItem {
                key: SwitchKey::Task(t.id),
                label: t.title.clone(),
                haystack: t.title.clone(),
                detail: format!("{} {p}", bucket_label(t.bucket)).trim().to_string(),
                glyph,
                color,
                depth: 0,
                section: "Tasks",
            }
        })
        .collect()
}

/// Rows for picking an open effort to move a task into: open efforts in id order, then
/// `Unsorted`.
pub fn effort_items(
    snap: &Snapshot,
    theme: &Theme,
    current: Option<EffortId>,
) -> Vec<PickerItem<SwitchKey>> {
    let mut open: Vec<_> = snap
        .efforts
        .iter()
        .filter(|e| e.id != UNSORTED_EFFORT && e.status == EffortStatus::Open)
        .collect();
    open.sort_by_key(|e| e.id);
    let mut items: Vec<PickerItem<SwitchKey>> = open
        .into_iter()
        .map(|e| {
            let kind = crate::buffers::tasks::efforts::kind_word(e.kind);
            let detail = if current == Some(e.id) {
                format!("{kind} · current")
            } else {
                kind.to_string()
            };
            PickerItem {
                key: SwitchKey::Effort(e.id),
                label: e.name.clone(),
                haystack: format!("{} {} {}", e.name, kind, e.question_or_goal),
                detail,
                glyph: "●",
                color: if current == Some(e.id) {
                    theme.focus
                } else {
                    theme.dim
                },
                depth: 0,
                section: "Open efforts",
            }
        })
        .collect();
    items.push(PickerItem {
        key: SwitchKey::Effort(UNSORTED_EFFORT),
        label: UNSORTED_EFFORT_NAME.to_owned(),
        haystack: UNSORTED_EFFORT_NAME.to_owned(),
        detail: if current == Some(UNSORTED_EFFORT) {
            "current".to_owned()
        } else {
            String::new()
        },
        glyph: "○",
        color: theme.dim,
        depth: 0,
        section: "Open efforts",
    });
    items
}

/// Rows for `:research`: the tasks that have research, with what each holds.
pub fn research_items(snap: &Snapshot, theme: &Theme) -> Vec<PickerItem<SwitchKey>> {
    snap.research
        .iter()
        .filter_map(|r| {
            let task = snap.tasks.iter().find(|t| t.id == r.task)?;
            let report = if r.report_ms.is_some() {
                "report"
            } else {
                "no report yet"
            };
            let (glyph, color) = if r.report_ms.is_some() {
                ("◆", theme.ok)
            } else {
                ("◇", theme.dim)
            };
            Some(PickerItem {
                key: SwitchKey::Task(task.id),
                label: task.title.clone(),
                haystack: task.title.clone(),
                detail: format!(
                    "{} rounds · {} findings · {} sources · {report}",
                    r.rounds.len(),
                    r.findings,
                    r.sources
                ),
                glyph,
                color,
                depth: 0,
                section: "Research",
            })
        })
        .collect()
}

/// Rows for relating `task` to another: every other task, with the ones already related marked.
pub fn relate_items(
    snap: &Snapshot,
    theme: &Theme,
    task: dovetail_api::tracking::task::TaskId,
) -> Vec<PickerItem<SwitchKey>> {
    let related = snap
        .tasks
        .iter()
        .find(|t| t.id == task)
        .map(|t| t.related.clone())
        .unwrap_or_default();
    task_items(snap, theme)
        .into_iter()
        .filter(|item| item.key != SwitchKey::Task(task))
        .map(|mut item| {
            if let SwitchKey::Task(id) = item.key
                && related.contains(&id)
            {
                item.glyph = "↔";
                item.detail = "related · ⏎ to unlink".into();
            }
            item
        })
        .collect()
}

/// Rows for the everything picker: tasks, then agents, then inbox items.
pub fn all_items(snap: &Snapshot, now_ms: i64, theme: &Theme) -> Vec<PickerItem<SwitchKey>> {
    let mut items = task_items(snap, theme);
    items.extend(agent_items(snap, now_ms, theme));
    let mut inbox: Vec<&InboxItem> = snap.inbox.iter().collect();
    inbox.sort_by_key(|i| Reverse((i.at_ms, i.id)));
    items.extend(inbox.into_iter().map(|item| {
        let name = snap
            .agents
            .iter()
            .find(|a| a.id == item.agent)
            .map_or(item.agent.0.as_str(), |a| a.name.as_str());
        let (glyph, color, label, body) = match &item.kind {
            InboxKind::Permission { tool, input, .. } => (
                "⚠",
                theme.needs_you,
                tool.clone(),
                crate::buffers::input_summary(snap, tool, input),
            ),
            InboxKind::Question { text, .. } => {
                ("?", theme.needs_you, "Question".into(), text.clone())
            }
            InboxKind::FinishedTurn { preview } => {
                ("✓", theme.ok, "Finished turn".into(), preview.clone())
            }
            InboxKind::Error { text } => ("✗", theme.error, "Error".into(), text.clone()),
            InboxKind::Proposal { kind, text, .. } => (
                "⚑",
                theme.needs_you,
                format!("Proposed {}", kind.as_str()),
                text.clone(),
            ),
            kind @ InboxKind::UnfiledFinding { .. } => (
                "⚑",
                theme.needs_you,
                "Unfiled finding".into(),
                crate::buffers::unfiled_title(kind),
            ),
            InboxKind::NewTangents { count } => (
                TANGENT_MARKER,
                theme.needs_you,
                "New tangents".into(),
                crate::buffers::tangents_title(*count),
            ),
        };
        PickerItem {
            key: SwitchKey::Inbox(item.id),
            label: format!("{name} {label}"),
            haystack: format!("{name} {label} {body}"),
            detail: fmt::ago(now_ms, item.at_ms),
            glyph,
            color,
            depth: 0,
            section: "Inbox",
        }
    }));
    items
}

/// The preview for a row: its heading and lines. An agent shows its latest turns last.
pub fn preview(
    snap: &Snapshot,
    key: &SwitchKey,
    width: usize,
    theme: &Theme,
    tz: &TimeZone,
) -> (&'static str, Vec<Line<'static>>) {
    match key {
        SwitchKey::Agent(id) => ("Preview", agent_preview(snap, id, width, theme, tz)),
        SwitchKey::Task(id) => (
            "Task",
            snap.tasks
                .iter()
                .find(|t| t.id == *id)
                .map(|t| task_detail::lines(snap, t, width, theme, tz))
                .unwrap_or_default(),
        ),
        SwitchKey::Command(name) => (
            "Command",
            command_preview(snap, name, width, theme).unwrap_or_default(),
        ),
        SwitchKey::Project(id) => (
            "Project",
            snap.projects
                .iter()
                .find(|p| p.id == *id)
                .map(|p| project_preview(p, width, theme))
                .unwrap_or_default(),
        ),
        SwitchKey::Inbox(id) => (
            "Inbox item",
            snap.inbox
                .iter()
                .find(|i| i.id == *id)
                .map(|i| inbox_preview(snap, i, width, theme))
                .unwrap_or_default(),
        ),
        SwitchKey::Effort(id) => ("Effort", effort_preview(snap, *id, width, theme)),
    }
}

fn effort_preview(
    snap: &Snapshot,
    id: EffortId,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    if id == UNSORTED_EFFORT {
        let mut out = vec![
            Line::from(Span::styled(UNSORTED_EFFORT_NAME, theme.accent())),
            Line::default(),
        ];
        out.extend(fmt::wrapped_lines(
            "Tasks not sorted into a named effort yet.",
            width,
            theme.body(),
        ));
        return out;
    }
    let Some(effort) = snap.efforts.iter().find(|e| e.id == id) else {
        return Vec::new();
    };
    let kind = crate::buffers::tasks::efforts::kind_word(effort.kind);
    let status = match effort.status {
        EffortStatus::Open => "open",
        EffortStatus::Closed => "closed",
    };
    let met = effort
        .criteria
        .iter()
        .filter(|c| c.state == CriterionState::Met)
        .count();
    let total = effort.criteria.len();
    let mut facts = vec![kind.to_string(), status.to_string()];
    if total > 0 {
        facts.push(format!("criteria {met}/{total} met"));
    }
    let mut out = vec![
        Line::from(Span::styled(effort.name.clone(), theme.accent())),
        Line::from(Span::styled(facts.join(" · "), theme.dim())),
    ];
    let goal = effort.question_or_goal.trim();
    if !goal.is_empty() {
        out.push(Line::default());
        out.extend(fmt::wrapped_lines(goal, width, theme.body()));
    }
    out
}

fn agent_preview(
    snap: &Snapshot,
    id: &AgentId,
    width: usize,
    theme: &Theme,
    tz: &TimeZone,
) -> Vec<Line<'static>> {
    let Some(agent) = snap.agents.iter().find(|a| &a.id == id) else {
        return Vec::new();
    };
    let (glyph, color) = status_glyph(agent.status, theme);
    let mut out = vec![Line::from(vec![
        Span::styled(glyph, theme.fg(color)),
        Span::raw(" "),
        Span::styled(agent.name.clone(), theme.accent()),
    ])];
    let kind = match agent.kind {
        AgentKind::Coordinator => "coordinator",
        AgentKind::EffortLead => "effort lead",
        AgentKind::Slice => "slice",
        AgentKind::Area => "area",
        AgentKind::Reviewer => "reviewer",
        AgentKind::SideChat => "side chat",
        AgentKind::Ideate => "idea",
        AgentKind::Ask => "ask",
        AgentKind::Tangent => "tangent",
        AgentKind::Home => "home",
        AgentKind::Subagent { background: true } => "background subagent",
        AgentKind::Subagent { background: false } => "subagent",
    };
    let mut facts = vec![kind.to_string()];
    if let Some(branch) = branch_of(snap, agent) {
        facts.push(branch.to_string());
    }
    facts.push(status_word(agent.status).to_string());
    if agent.subagent_tokens > 0 {
        facts.push(format!(
            "{} tokens in subagents",
            fmt::tokens(agent.subagent_tokens)
        ));
    }
    out.push(Line::from(Span::styled(facts.join(" · "), theme.dim())));
    out.push(Line::default());

    if let Some(progress) = &agent.progress {
        out.push(Line::from(Span::styled(
            progress.description.clone(),
            theme.body(),
        )));
        let mut facts = vec![format!("{} tool uses", progress.tool_uses)];
        if let Some(t) = &progress.last_tool {
            facts.push(format!("last {t}"));
        }
        if progress.total_tokens > 0 {
            facts.push(format!("{} tokens", fmt::tokens(progress.total_tokens)));
        }
        if progress.duration_ms > 0 {
            facts.push(fmt::duration(progress.duration_ms));
        }
        out.push(Line::from(Span::styled(facts.join(" · "), theme.dim())));
        if let Some(file) = &progress.output_file {
            out.push(Line::from(Span::styled(
                format!("output {}", file.display()),
                theme.dim(),
            )));
        }
        if let Some(summary) = &progress.summary {
            out.push(Line::default());
            out.extend(fmt::wrapped_lines(summary, width, theme.body()));
        }
        return out;
    }
    if let Some(tail) = snap.conversations.get(id) {
        let from = tail.entries.len().saturating_sub(6);
        let folded = HashSet::new();
        let expanded = HashSet::new();
        let params = transcript::Params {
            width,
            theme,
            tz,
            agent: &agent.name,
            streaming: None,
            folded: &folded,
            expanded: &expanded,
            collapsed: &HashSet::new(),
            newest: transcript::newest_reply(&tail.entries[from..]),
        };
        out.extend(transcript::build(&tail.entries[from..], &params, &mut Cache::default()).lines);
    }
    out
}

/// A command's name, arguments and description; Dovetail's own say so.
fn command_preview(
    snap: &Snapshot,
    name: &str,
    width: usize,
    theme: &Theme,
) -> Option<Vec<Line<'static>>> {
    let entry = merged_commands(snap.commands.values().flatten())
        .into_iter()
        .find(|c| c.name == name)?;
    let mut out = vec![Line::from(Span::styled(
        with_hint(&format!("/{name}"), &entry.hint),
        theme.accent(),
    ))];
    if entry.dovetail {
        out.push(Line::from(Span::styled(
            format!("{DOVETAIL_GLYPH} Dovetail command: answered here, never sent to Claude Code"),
            theme.fg(theme.focus),
        )));
    }
    out.push(Line::default());
    out.extend(fmt::wrapped_lines(&entry.description, width, theme.body()));
    Some(out)
}

/// The marker a research project carries in the project switcher.
pub const RESEARCH_MARKER: &str = "◇";

/// The marker of Tangents, the built-in research project, and of tangents (ADR 0017).
pub const TANGENT_MARKER: &str = "↗";

/// Whether `p` is Tangents, the built-in research project.
pub fn is_tangents(p: &ProjectSummary) -> bool {
    p.id.0 == TANGENTS_PROJECT
}

/// The projects in switcher order: as the core lists them (most recently opened first), with
/// Tangents pinned last (ADR 0017).
pub fn projects_in_order(snap: &Snapshot) -> Vec<&ProjectSummary> {
    let mut out: Vec<&ProjectSummary> = snap.projects.iter().collect();
    out.sort_by_key(|p| is_tangents(p));
    out
}

/// Rows for the project switcher (`<leader>pp`): every registered project, most recently opened
/// first, as the core lists them, and Tangents last with its own marker [`TANGENT_MARKER`]. A
/// research project is marked [`RESEARCH_MARKER`] and says `research` where a code project
/// shows its folder. A custom working directory (ADR 0031) is the folder shown; one with no
/// repos keeps the research marker (ADR 0031 amendment). The open one says `open`.
pub fn project_items(snap: &Snapshot, theme: &Theme) -> Vec<PickerItem<SwitchKey>> {
    let open = snap.project.as_ref().map(|p| &p.id);
    projects_in_order(snap)
        .into_iter()
        .map(|p| {
            let research = p.kind == ProjectKind::Research;
            let tangents = is_tangents(p);
            let marked = research || (p.repos.is_empty() && p.working_dir.is_some());
            let mut detail = if tangents {
                "built in · your tangents".to_string()
            } else if let Some(dir) = &p.working_dir {
                dir.display().to_string()
            } else if research {
                "research".to_string()
            } else {
                p.repo_path.display().to_string()
            };
            if open == Some(&p.id) {
                detail = format!("open · {detail}");
            }
            PickerItem {
                key: SwitchKey::Project(p.id.clone()),
                label: p.name.clone(),
                haystack: format!("{} {} {}", p.name, p.id.0, p.kind.as_str()),
                detail,
                glyph: if tangents {
                    TANGENT_MARKER
                } else if marked {
                    RESEARCH_MARKER
                } else {
                    "·"
                },
                color: if marked { theme.cite } else { theme.dim },
                depth: 0,
                section: "Projects",
            }
        })
        .collect()
}

/// The preview for a row of `<leader>fr`'s project picker: browsing reads, it does not open.
pub fn browse_preview(
    snap: &Snapshot,
    key: &SwitchKey,
    width: usize,
    theme: &Theme,
) -> (&'static str, Vec<Line<'static>>) {
    let SwitchKey::Project(id) = key else {
        return ("Project", Vec::new());
    };
    let Some(p) = snap.projects.iter().find(|p| p.id == *id) else {
        return ("Project", Vec::new());
    };
    let open = snap.project.as_ref().is_some_and(|o| o.id == *id);
    let text = if open {
        "The open project. Enter shows its library again."
    } else if p.kind == ProjectKind::Research {
        "Enter shows its research and decisions in the library, read-only. It stays closed: \
         <leader>pp opens it."
    } else {
        "Enter shows its research, decisions and docs in the library, read-only. It stays \
         closed: <leader>pp opens it."
    };
    let mut out = vec![
        Line::from(Span::styled(p.name.clone(), theme.accent())),
        Line::default(),
    ];
    out.extend(fmt::wrapped_lines(text, width, theme.body()));
    ("Browse", out)
}

/// Rows for picking the project a tangent goes to: every project but Tangents.
pub fn tangent_target_items(snap: &Snapshot, theme: &Theme) -> Vec<PickerItem<SwitchKey>> {
    project_items(snap, theme)
        .into_iter()
        .filter(|item| !matches!(&item.key, SwitchKey::Project(id) if id.0 == TANGENTS_PROJECT))
        .collect()
}

/// The label of the profile picker's first row: keep the profile commented out.
pub const NO_PROFILE: &str = "(none: use default)";

/// The profile picker after `:project add` (task #31): the default first, so Enter skips
/// safely, then each profile in config.toml.
pub fn profile_items(profiles: &[String], theme: &Theme) -> Vec<PickerItem<Option<String>>> {
    let none = PickerItem {
        key: None,
        label: NO_PROFILE.into(),
        haystack: format!("{NO_PROFILE} default"),
        detail: "~/.claude".into(),
        glyph: "·",
        color: theme.dim,
        depth: 0,
        section: "Profiles",
    };
    std::iter::once(none)
        .chain(profiles.iter().map(|name| PickerItem {
            key: Some(name.clone()),
            label: name.clone(),
            haystack: name.clone(),
            detail: "config.toml".into(),
            glyph: "·",
            color: theme.dim,
            depth: 0,
            section: "Profiles",
        }))
        .collect()
}

/// The preview of a profile picker row: what choosing it writes into `recipe`.
pub fn profile_preview(
    profile: Option<&str>,
    recipe: &std::path::Path,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let what = match profile {
        Some(name) => format!(
            "Writes profile = \"{name}\" into {}. This project's sessions run under that Claude \
             account from their next start.",
            recipe.display()
        ),
        None => format!(
            "Leaves profile commented out in {}. Sessions use your default Claude account; edit \
             the file to change it later.",
            recipe.display()
        ),
    };
    fmt::wrapped_lines(&what, width, theme.body())
}

fn project_preview(p: &ProjectSummary, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let what = match (&p.working_dir, p.kind) {
        (Some(dir), _) => format!(
            "project in its own folder {}: the coordinator runs there",
            dir.display()
        ),
        (None, ProjectKind::Code) => format!("code project in {}", p.repo_path.display()),
        (None, ProjectKind::Research) => format!(
            "research project: no repo, no slices; its sessions run in {}",
            p.repo_path.display()
        ),
    };
    let mut out = vec![
        Line::from(Span::styled(p.name.clone(), theme.accent())),
        Line::default(),
    ];
    for text in [
        what,
        "Enter opens it: this project's sessions stop and resume when you come back.".into(),
    ] {
        out.extend(fmt::wrapped_lines(&text, width, theme.body()));
        out.push(Line::default());
    }
    out
}

fn inbox_preview(
    snap: &Snapshot,
    item: &InboxItem,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let name = snap
        .agents
        .iter()
        .find(|a| a.id == item.agent)
        .map_or(item.agent.0.as_str(), |a| a.name.as_str());
    let (head, body) = match &item.kind {
        InboxKind::Permission { tool, input, .. } => (
            format!("{name} asks to use {tool}"),
            crate::buffers::input_summary(snap, tool, input),
        ),
        InboxKind::Question { text } if item.options.is_empty() => {
            (format!("{name} asks"), text.clone())
        }
        InboxKind::Question { text } => (
            format!("{name} asks"),
            format!("{text}\n\n{}", numbered_options(&item.options)),
        ),
        InboxKind::FinishedTurn { preview } => (format!("{name} finished a turn"), preview.clone()),
        InboxKind::Error { text } => (format!("{name} hit an error"), text.clone()),
        InboxKind::Proposal { kind, text, .. } => {
            (format!("{name} proposes a {}", kind.as_str()), text.clone())
        }
        kind @ InboxKind::UnfiledFinding { .. } => (
            format!("{name}'s subagent found something with no round open"),
            crate::buffers::unfiled_title(kind),
        ),
        InboxKind::NewTangents { count } => (
            "Tangents waiting for triage".to_string(),
            crate::buffers::tangents_title(*count),
        ),
    };
    let mut out = vec![
        Line::from(Span::styled(head, theme.accent())),
        Line::default(),
    ];
    out.extend(fmt::wrapped_lines(&body, width, theme.body()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::agents::model::DriverKind;
    use dovetail_api::{
        Snapshot,
        activity::inbox::{InboxId, InboxItem, InboxKind},
        agents::agent::{
            Agent, AgentId, AgentKind, AgentStatus, PermissionMode, SessionLock, SlashCommand,
        },
    };

    fn agent(id: &str, status: AgentStatus, last: i64, parent: Option<&str>) -> Agent {
        Agent {
            id: AgentId(id.into()),
            name: id.into(),
            kind: if parent.is_some() {
                AgentKind::Subagent { background: false }
            } else {
                AgentKind::Slice
            },
            parent: parent.map(|p| AgentId(p.into())),
            task: None,
            effort_id: None,
            worktree: None,
            status,
            status_line: String::new(),
            memory_mb: None,
            cost_usd: 0.0,
            permission_mode: PermissionMode::Auto,
            context_pct: None,
            progress: None,
            last_activity_ms: last,
            lock: SessionLock::Headless,
            model: None,
            effort: None,
            subagent_tokens: 0,
            tool: None,
            driver: DriverKind::Claude,
        }
    }

    fn names(snap: &Snapshot) -> Vec<(String, usize)> {
        agent_order(snap)
            .into_iter()
            .map(|(a, d)| (a.name.clone(), d))
            .collect()
    }

    #[test]
    fn agents_that_need_you_come_first_then_the_most_recent() {
        let snap = Snapshot {
            agents: vec![
                agent("old", AgentStatus::Idle, 10, None),
                agent("recent", AgentStatus::Working, 90, None),
                agent("blocked", AgentStatus::NeedsYou, 5, None),
            ],
            ..Snapshot::default()
        };
        let order: Vec<String> = names(&snap).into_iter().map(|(n, _)| n).collect();
        assert_eq!(order, vec!["blocked", "recent", "old"]);
    }

    #[test]
    fn an_inbox_item_counts_as_needing_you_even_before_the_status_catches_up() {
        let mut snap = Snapshot {
            agents: vec![
                agent("recent", AgentStatus::Working, 90, None),
                agent("quiet", AgentStatus::Idle, 1, None),
            ],
            ..Snapshot::default()
        };
        snap.inbox.push(InboxItem {
            options: Vec::new(),
            round: None,
            title: None,
            id: InboxId(1),
            agent: AgentId("quiet".into()),
            at_ms: 0,
            kind: InboxKind::FinishedTurn {
                preview: String::new(),
            },
        });
        assert_eq!(names(&snap)[0].0, "quiet");
    }

    #[test]
    fn subagents_sit_under_their_parent_one_level_in() {
        let snap = Snapshot {
            agents: vec![
                agent("sub-old", AgentStatus::Done, 1, Some("parent")),
                agent("other", AgentStatus::Working, 50, None),
                agent("parent", AgentStatus::Working, 100, None),
                agent("sub-new", AgentStatus::Working, 60, Some("parent")),
            ],
            ..Snapshot::default()
        };
        assert_eq!(
            names(&snap),
            vec![
                ("parent".into(), 0),
                ("sub-new".into(), 1),
                ("sub-old".into(), 1),
                ("other".into(), 0),
            ]
        );
    }

    #[test]
    fn a_subagent_whose_parent_is_gone_is_listed_on_its_own() {
        let snap = Snapshot {
            agents: vec![agent("orphan", AgentStatus::Working, 1, Some("gone"))],
            ..Snapshot::default()
        };
        assert_eq!(names(&snap), vec![("orphan".into(), 0)]);
    }

    fn skill(name: &str, hint: &str) -> SlashCommand {
        SlashCommand {
            name: name.into(),
            description: format!("{name} things"),
            argument_hint: hint.into(),
        }
    }

    #[test]
    fn dovetail_commands_come_first_marked_and_hide_claude_codes_namesakes() {
        let theme = Theme::default();
        let items = command_items(
            &[
                skill("compact", ""),
                skill("handoff", ""),
                skill("model", ""),
            ],
            &theme,
        );
        let labels: Vec<_> = items.iter().map(|i| (i.label.as_str(), i.glyph)).collect();
        assert_eq!(
            labels,
            vec![
                ("/model", "◆"),
                ("/mcp", "◆"),
                ("/usage", "◆"),
                ("/handoff", "◆"),
                ("/fresh", "◆"),
                ("/compact", "/")
            ]
        );
        assert!(items[0].detail.starts_with("Dovetail"));
        assert_eq!(items[5].detail, "");
    }

    #[test]
    fn every_dovetail_command_is_marked() {
        let items = command_items(&[], &Theme::default());
        assert_eq!(items.len(), slash::DOVETAIL_SLASH.len());
        assert!(items.iter().all(|i| i.glyph == DOVETAIL_GLYPH));
    }

    #[test]
    fn the_preview_gives_arguments_and_says_who_answers() {
        let theme = Theme::default();
        let mut snap = Snapshot::default();
        snap.commands
            .insert(AgentId("c".into()), vec![skill("compact", "[focus]")]);
        let text = |name: &str| -> String {
            command_preview(&snap, name, 60, &theme)
                .unwrap()
                .iter()
                .map(|l| l.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let theirs = text("compact");
        assert!(theirs.contains("/compact [focus]") && theirs.contains("compact things"));
        assert!(!theirs.contains("Dovetail command"));
        let own = text("model");
        assert!(own.contains("/model [name]") && own.contains("Dovetail command"));
        assert!(command_preview(&snap, "nope", 60, &theme).is_none());
    }
}
