//! The text of `tasks_list` and `tasks_get` (task #20): compact lines and markdown a model reads
//! without parsing JSON. Pure functions, so the wording is tested without a core.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use dovetail_api::agents::agent::Agent;
use dovetail_api::tracking::{
    decision::{Decision, DecisionAuthor},
    effort::{Build, BuildStage, Effort, EffortId, EffortStatus},
    task::{Bucket, PLevel, Task, TaskId, TaskStatus},
};
use dovetail_tools::task::{BucketFilter, ListTasks};
use serde::Serialize;

/// Longest title `tasks_list` shows before cutting it with `…`.
const TITLE_MAX: usize = 100;

/// The wire word of a snake_case enum value (`in_progress`, `needs_you`).
fn word(value: impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => s,
        other => format!("{other:?}"),
    }
}

fn bucket_word(bucket: Option<Bucket>) -> String {
    bucket.map_or_else(|| "unsorted".into(), word)
}

/// Now, Next, Unsorted, Later.
fn bucket_rank(bucket: Option<Bucket>) -> u8 {
    match bucket {
        Some(Bucket::Now) => 0,
        Some(Bucket::Next) => 1,
        None => 2,
        Some(Bucket::Later) => 3,
    }
}

fn ids(list: &[TaskId]) -> String {
    list.iter()
        .map(|id| format!("#{}", id.0))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A build's planned tasks.
fn planned(build: &Build) -> String {
    let tasks: Vec<TaskId> = build.jobs.iter().map(|j| j.task).collect();
    let word = if build.is_large() { "tasks" } else { "task" };
    format!("{word} {}", ids(&tasks))
}

fn workers_note(workers: &[&Agent]) -> String {
    match workers {
        [] => String::new(),
        [one] => format!(" (worker {})", one.name),
        many => format!(
            " (workers {})",
            many.iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `tasks_list`'s answer: one line per matching task, Now, Next, Unsorted, Later, then by
/// priority (none last) and id. `workers` gives who works on a task.
pub(crate) fn task_list<'a>(
    tasks: &[Task],
    efforts: &BTreeMap<EffortId, Effort>,
    filter: &ListTasks,
    workers: impl Fn(TaskId) -> Vec<&'a Agent>,
) -> String {
    let mut shown: Vec<&Task> = tasks
        .iter()
        .filter(|t| match filter.status {
            Some(status) => t.status == status,
            None => filter.include_archived || t.status != TaskStatus::Archived,
        })
        .filter(|t| {
            filter
                .bucket
                .is_none_or(|b: BucketFilter| b.matches(t.bucket))
        })
        .collect();
    if shown.is_empty() {
        return "No tasks match.".into();
    }
    shown.sort_by_key(|t| {
        (
            bucket_rank(t.bucket),
            t.p_level.map_or(u8::MAX, |p| p as u8),
            t.id,
        )
    });
    shown
        .into_iter()
        .map(|task| task_line(task, &workers(task.id), efforts))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One task as a line of `tasks_list` (also `tasks_update`'s answer):
/// `#3 [in_progress · now · P2 · effort:providers · criterion:1] title (worker work)`.
pub(crate) fn task_line(
    task: &Task,
    workers: &[&Agent],
    efforts: &BTreeMap<EffortId, Effort>,
) -> String {
    let mut tags = vec![word(task.status), bucket_word(task.bucket)];
    if let Some(p) = task.p_level {
        tags.push(word(p));
    }
    let effort_tag = match efforts.get(&task.effort) {
        Some(e) => format!("effort:{}", e.name),
        None => format!("effort:{}", task.effort.0),
    };
    tags.push(effort_tag);
    if let Some(criterion) = task.criterion {
        tags.push(format!("criterion:{}", criterion.0));
    }
    let title: String = if task.title.chars().count() > TITLE_MAX {
        let cut: String = task.title.chars().take(TITLE_MAX).collect();
        format!("{}…", cut.trim_end())
    } else {
        task.title.clone()
    };
    format!(
        "#{} [{}] {}{}",
        task.id.0,
        tags.join(" · "),
        title,
        workers_note(workers)
    )
}

fn author(by: &DecisionAuthor) -> String {
    match by {
        DecisionAuthor::User => "user".into(),
        DecisionAuthor::Agent(agent) => format!("agent {}", agent.0),
    }
}

/// `tasks_get`'s answer: the task in compact markdown, its effort and criterion, its workers,
/// and its decision log oldest first, each entry marked with what superseded it.
pub(crate) fn task_detail(
    task: &Task,
    efforts: &BTreeMap<EffortId, Effort>,
    workers: &[&Agent],
    decisions: &[Decision],
) -> String {
    let mut out = format!("# #{} {}\n\n", task.id.0, task.title);
    let priority = task
        .p_level
        .map_or_else(|| "none".into(), |p: PLevel| word(p));
    let _ = writeln!(
        out,
        "Status: {} · Bucket: {} · Priority: {}",
        word(task.status),
        bucket_word(task.bucket),
        priority
    );
    let effort = efforts.get(&task.effort);
    match effort {
        Some(e) => {
            let _ = writeln!(out, "Effort: {} ({})", e.id.0, e.name);
        }
        None => {
            let _ = writeln!(out, "Effort: {}", task.effort.0);
        }
    }
    if let Some(cid) = task.criterion {
        let text = effort
            .and_then(|e| e.criteria.iter().find(|c| c.id == cid))
            .map(|c| c.text.as_str());
        match text {
            Some(text) => {
                let _ = writeln!(out, "Criterion: {} — {text}", cid.0);
            }
            None => {
                let _ = writeln!(out, "Criterion: {}", cid.0);
            }
        }
    }
    if let Some(of) = task.follow_up_of {
        let _ = writeln!(out, "Follow-up of: #{}", of.0);
    }
    if !task.related.is_empty() {
        let _ = writeln!(out, "Related: {}", ids(&task.related));
    }
    if !task.deps.is_empty() {
        let _ = writeln!(out, "Depends on: {}", ids(&task.deps));
    }
    if let Some(pr) = task.pr {
        let _ = writeln!(out, "PR: #{pr}");
    }
    if task.coordinator_created {
        out.push_str("New to the user: the coordinator created it or moved it into Now, and the user has not seen it yet.\n");
    }

    out.push_str("\n## Notes\n\n");
    if task.notes.trim().is_empty() {
        out.push_str("None.\n");
    } else {
        let _ = writeln!(out, "{}", task.notes.trim_end());
    }

    out.push_str("\n## Agents\n\n");
    if workers.is_empty() {
        out.push_str("Nobody works on it.\n");
    }
    for worker in workers {
        let _ = write!(out, "- {}: {}", worker.name, word(worker.status));
        if !worker.status_line.is_empty() {
            let _ = write!(out, ", \"{}\"", worker.status_line);
        }
        out.push('\n');
    }

    out.push_str("\n## Decisions, oldest first\n\n");
    if decisions.is_empty() {
        out.push_str("None logged.\n");
    }
    for d in decisions {
        let _ = write!(out, "- D{} ({}): {}", d.id.0, author(&d.by), d.text);
        if let Some(later) = decisions.iter().find(|l| l.supersedes == Some(d.id)) {
            let _ = write!(out, " [superseded by D{}]", later.id.0);
        }
        out.push('\n');
        if let Some(old) = d.supersedes {
            let _ = writeln!(out, "  Supersedes: D{}", old.0);
        }
        if let Some(why) = d.why.as_deref().filter(|w| !w.trim().is_empty()) {
            let _ = writeln!(out, "  Why: {why}");
        }
        if !d.evidence.is_empty() {
            let ids: Vec<String> = d.evidence.iter().map(ToString::to_string).collect();
            let _ = writeln!(out, "  Evidence: {}", ids.join(", "));
        }
        for alt in &d.alternatives {
            match alt.why_not.as_deref().filter(|w| !w.trim().is_empty()) {
                Some(why_not) => {
                    let _ = writeln!(out, "  Rejected: {}, because {why_not}", alt.option);
                }
                None => {
                    let _ = writeln!(out, "  Rejected: {}", alt.option);
                }
            }
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// `efforts_list`'s answer: each matching effort with its id, name, kind, status, goal/question,
/// non-empty "where was I" fields, criteria (`[id] [state] text` + evidence if any), and
/// non-archived tasks.
pub(crate) fn effort_list(
    efforts: &BTreeMap<EffortId, Effort>,
    tasks: &[Task],
    include_closed: bool,
) -> String {
    let shown: Vec<&Effort> = efforts
        .values()
        .filter(|e| include_closed || e.status != EffortStatus::Closed)
        .collect();
    if shown.is_empty() {
        return "No efforts match.".into();
    }
    let mut out = String::new();
    for (idx, effort) in shown.into_iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let _ = writeln!(
            out,
            "## Effort {}: {} [{} · {}]",
            effort.id.0,
            effort.name,
            word(effort.kind),
            word(effort.status)
        );
        if !effort.question_or_goal.trim().is_empty() {
            let _ = writeln!(out, "Goal: {}", effort.question_or_goal.trim());
        }
        let w = &effort.where_was_i;
        let has_wwi = !w.last_done.trim().is_empty()
            || !w.waits_on_you.trim().is_empty()
            || !w.next_step.trim().is_empty();
        if has_wwi {
            out.push_str("Where was I:\n");
            if !w.last_done.trim().is_empty() {
                let _ = writeln!(out, "- Last done: {}", w.last_done.trim());
            }
            if !w.waits_on_you.trim().is_empty() {
                let _ = writeln!(out, "- Waits on you: {}", w.waits_on_you.trim());
            }
            if !w.next_step.trim().is_empty() {
                let _ = writeln!(out, "- Next step: {}", w.next_step.trim());
            }
        }
        if let Some(b) = &effort.build {
            let _ = writeln!(
                out,
                "Build: {}, {}, stage {}{}",
                planned(b),
                b.size,
                word(b.stage),
                match b.stage {
                    BuildStage::Shape if b.waits_for_go() => ", waits for the user's go",
                    BuildStage::Build if b.is_queued() => ", waits in the queue",
                    BuildStage::Shape => ", the user wants another plan",
                    BuildStage::Try => ", waits for the user to try it",
                    _ => "",
                }
            );
        }
        if !effort.criteria.is_empty() {
            out.push_str("Criteria:\n");
            for c in &effort.criteria {
                let evidence = c
                    .evidence
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| format!(" — evidence: {}", s.trim()))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "- [{}] [{}] {}{evidence}",
                    c.id.0,
                    word(c.state),
                    c.text
                );
            }
        }
        let mut effort_tasks: Vec<&Task> = tasks
            .iter()
            .filter(|t| t.effort == effort.id && t.status != TaskStatus::Archived)
            .collect();
        effort_tasks.sort_by_key(|t| {
            (
                bucket_rank(t.bucket),
                t.p_level.map_or(u8::MAX, |p| p as u8),
                t.id,
            )
        });
        if !effort_tasks.is_empty() {
            out.push_str("Tasks:\n");
            for t in effort_tasks {
                let mut tags = vec![word(t.status), bucket_word(t.bucket)];
                if let Some(p) = t.p_level {
                    tags.push(word(p));
                }
                if let Some(c) = t.criterion {
                    tags.push(format!("criterion:{}", c.0));
                }
                let _ = writeln!(out, "- #{} [{}] {}", t.id.0, tags.join(" · "), t.title);
            }
        }
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::agents::agent::AgentId;
    use dovetail_api::tracking::decision::{Alternative, DecisionId};
    use dovetail_api::tracking::effort::{
        Criterion, CriterionId, CriterionState, EffortKind, UNSORTED_EFFORT, UNSORTED_EFFORT_NAME,
        WhereWasI,
    };

    fn default_efforts() -> BTreeMap<EffortId, Effort> {
        let mut map = BTreeMap::new();
        map.insert(
            UNSORTED_EFFORT,
            Effort {
                id: UNSORTED_EFFORT,
                name: UNSORTED_EFFORT_NAME.into(),
                kind: EffortKind::Cleanup,
                question_or_goal: "Tasks not sorted into an effort yet".into(),
                status: EffortStatus::Open,
                where_was_i: WhereWasI::default(),
                criteria: Vec::new(),
                build: None,
            },
        );
        map
    }

    fn task(id: i64, bucket: Option<Bucket>, p: Option<PLevel>, status: TaskStatus) -> Task {
        Task {
            id: TaskId(id),
            title: format!("task {id}"),
            status,
            p_level: p,
            bucket,
            order: 0,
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

    fn sample() -> Vec<Task> {
        use Bucket::*;
        use PLevel::*;
        use TaskStatus::*;
        vec![
            task(1, Some(Later), Some(P0), Todo),
            task(2, None, None, Todo),
            task(3, Some(Now), Some(P2), InProgress),
            task(4, Some(Now), Some(P1), Todo),
            task(5, Some(Next), None, Done),
            task(6, Some(Next), Some(P3), Archived),
            task(7, None, Some(P1), Todo),
        ]
    }

    fn order(text: &str) -> Vec<&str> {
        text.lines()
            .map(|l| l.split_whitespace().next().unwrap_or(""))
            .collect()
    }

    #[test]
    fn list_orders_by_bucket_then_priority_then_id_and_hides_archived() {
        let efforts = default_efforts();
        let text = task_list(&sample(), &efforts, &ListTasks::default(), |_| vec![]);
        assert_eq!(order(&text), ["#4", "#3", "#5", "#7", "#2", "#1"]);
        assert!(
            text.contains("#4 [todo · now · P1 · effort:unsorted] task 4"),
            "{text}"
        );
        assert!(
            text.contains("#2 [todo · unsorted · effort:unsorted] task 2"),
            "{text}"
        );
    }

    #[test]
    fn list_filters_by_bucket_status_and_archived() {
        let tasks = sample();
        let efforts = default_efforts();
        let list = |f: ListTasks| task_list(&tasks, &efforts, &f, |_| vec![]);
        let unsorted = list(ListTasks {
            bucket: Some(BucketFilter::Unsorted),
            ..ListTasks::default()
        });
        assert_eq!(order(&unsorted), ["#7", "#2"]);
        let todo = list(ListTasks {
            status: Some(TaskStatus::Todo),
            ..ListTasks::default()
        });
        assert_eq!(order(&todo), ["#4", "#7", "#2", "#1"]);
        let all = list(ListTasks {
            include_archived: true,
            ..ListTasks::default()
        });
        // In Next, #6 (P3) before #5 (no priority).
        assert_eq!(order(&all), ["#4", "#3", "#6", "#5", "#7", "#2", "#1"]);
        let archived = list(ListTasks {
            status: Some(TaskStatus::Archived),
            ..ListTasks::default()
        });
        assert_eq!(order(&archived), ["#6"]);
        let none = list(ListTasks {
            bucket: Some(BucketFilter::Later),
            status: Some(TaskStatus::Done),
            ..ListTasks::default()
        });
        assert_eq!(none, "No tasks match.");
    }

    #[test]
    fn detail_shows_effort_criterion_and_decision_log_with_supersession() {
        let mut efforts = default_efforts();
        efforts.insert(
            EffortId(2),
            Effort {
                id: EffortId(2),
                name: "guest-checkout".into(),
                kind: EffortKind::Feature,
                question_or_goal: "A buyer pays without an account".into(),
                status: EffortStatus::Open,
                where_was_i: WhereWasI::default(),
                criteria: vec![Criterion {
                    claim_title: None,
                    claimed_ms: None,
                    id: CriterionId(5),
                    effort: EffortId(2),
                    text: "pay as guest end to end".into(),
                    state: CriterionState::Open,
                    evidence: None,
                }],
                build: None,
            },
        );
        let mut t = task(
            12,
            Some(Bucket::Now),
            Some(PLevel::P1),
            TaskStatus::InProgress,
        );
        t.notes = "Do the thing.".into();
        t.follow_up_of = Some(TaskId(9));
        t.related = vec![TaskId(3), TaskId(4)];
        t.effort = EffortId(2);
        t.criterion = Some(CriterionId(5));
        let decisions = vec![
            Decision {
                id: DecisionId(1),
                task: TaskId(12),
                at_ms: 0,
                by: DecisionAuthor::User,
                text: "use A".into(),
                why: Some("simple".into()),
                alternatives: vec![Alternative {
                    option: "B".into(),
                    why_not: Some("slow".into()),
                }],
                supersedes: None,
                evidence: Vec::new(),
            },
            Decision {
                id: DecisionId(2),
                task: TaskId(12),
                at_ms: 1,
                by: DecisionAuthor::Agent(AgentId("slice-x".into())),
                text: "use C".into(),
                why: None,
                alternatives: vec![],
                supersedes: Some(DecisionId(1)),
                evidence: Vec::new(),
            },
        ];
        let line = task_line(&t, &[], &efforts);
        assert_eq!(
            line,
            "#12 [in_progress · now · P1 · effort:guest-checkout · criterion:5] task 12"
        );
        let text = task_detail(&t, &efforts, &[], &decisions);
        for want in [
            "# #12 task 12",
            "Status: in_progress · Bucket: now · Priority: P1",
            "Effort: 2 (guest-checkout)",
            "Criterion: 5 — pay as guest end to end",
            "Follow-up of: #9",
            "Related: #3, #4",
            "Do the thing.",
            "Nobody works on it.",
            "- D1 (user): use A [superseded by D2]",
            "  Why: simple",
            "  Rejected: B, because slow",
            "- D2 (agent slice-x): use C",
            "  Supersedes: D1",
        ] {
            assert!(text.contains(want), "missing {want:?} in:\n{text}");
        }
        assert!(text.find("D1 (").unwrap() < text.find("D2 (").unwrap());
    }

    #[test]
    fn effort_list_shows_metadata_where_was_i_criteria_and_non_archived_tasks() {
        let mut efforts = default_efforts();
        efforts.insert(
            EffortId(2),
            Effort {
                id: EffortId(2),
                name: "guest-checkout".into(),
                kind: EffortKind::Feature,
                question_or_goal: "Pay without an account".into(),
                status: EffortStatus::Open,
                where_was_i: WhereWasI {
                    last_done: "Merged API".into(),
                    waits_on_you: String::new(),
                    next_step: "Send receipt email".into(),
                },
                criteria: vec![
                    Criterion {
                        claim_title: None,
                        claimed_ms: None,
                        id: CriterionId(1),
                        effort: EffortId(2),
                        text: "pay as guest".into(),
                        state: CriterionState::Claimed,
                        evidence: Some("PR #41".into()),
                    },
                    Criterion {
                        claim_title: None,
                        claimed_ms: None,
                        id: CriterionId(2),
                        effort: EffortId(2),
                        text: "receipt sent".into(),
                        state: CriterionState::Open,
                        evidence: None,
                    },
                ],
                build: None,
            },
        );
        efforts.insert(
            EffortId(3),
            Effort {
                id: EffortId(3),
                name: "old-cleanup".into(),
                kind: EffortKind::Cleanup,
                question_or_goal: "Done".into(),
                status: EffortStatus::Closed,
                where_was_i: WhereWasI::default(),
                criteria: Vec::new(),
                build: None,
            },
        );
        let mut t1 = task(10, Some(Bucket::Now), Some(PLevel::P1), TaskStatus::Todo);
        t1.effort = EffortId(2);
        t1.criterion = Some(CriterionId(1));
        let mut t2 = task(11, Some(Bucket::Next), None, TaskStatus::Archived);
        t2.effort = EffortId(2);
        let tasks = vec![t1, t2];

        let open = effort_list(&efforts, &tasks, false);
        for want in [
            "## Effort 1: unsorted [cleanup · open]",
            "## Effort 2: guest-checkout [feature · open]",
            "Goal: Pay without an account",
            "Where was I:",
            "- Last done: Merged API",
            "- Next step: Send receipt email",
            "- [1] [claimed] pay as guest — evidence: PR #41",
            "- [2] [open] receipt sent",
            "- #10 [todo · now · P1 · criterion:1] task 10",
        ] {
            assert!(open.contains(want), "missing {want:?} in:\n{open}");
        }
        assert!(!open.contains("Waits on you:"), "{open}");
        assert!(!open.contains("old-cleanup"), "{open}");
        assert!(!open.contains("#11"), "archived task hidden:\n{open}");

        let all = effort_list(&efforts, &tasks, true);
        assert!(
            all.contains("## Effort 3: old-cleanup [cleanup · closed]"),
            "{all}"
        );
    }
}
