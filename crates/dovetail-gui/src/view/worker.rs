//! A worker's page: its job, its to-do list, where its branch stands, and what it changed. Its
//! chat, the page's second tab, is a view of its own ([`super::chat::beside`]): words arrive all
//! the time, and must not send the changes along again.
//!
//! The changes are not in the snapshot: they are asked for when the page opens, and again when
//! the core has looked at the worktree afresh, which it does after each turn. Only the files
//! that are open take their lines to the page. Paths and lines are untrusted, so they go there
//! as text with the characters nobody can see written out.

use std::collections::BTreeSet;

use dovetail_api::agent::{Agent, AgentId, AgentStatus};
use dovetail_api::code::worktree::{
    ChangeKind, ChangesError, FileChange, FileContent, LineKind, PrLookup, PrState,
    WorktreeCommand, WorktreeDiff, WorktreeEvent, WorktreeInfo,
};
use dovetail_api::{Command, Event, Snapshot};
use serde::Serialize;

use super::page::{Change, Line};
use super::side::{self, Step, WorkerState};
use super::{Tone, area, tone};
use crate::format::visible;

/// Files open by themselves, from the first on, until they have this many lines together.
const OPEN_LINES: usize = 200;

/// The worker on the page.
#[derive(Debug, Clone)]
pub struct Looking {
    /// Who it is.
    pub agent: AgentId,
    /// Its name and colour, for when it is closed while its page is open.
    known: (String, Option<Tone>),
    /// What it changed; `None` until the core has answered.
    changes: Option<Result<WorktreeDiff, ChangesError>>,
    /// The files whose lines are shown.
    open: BTreeSet<String>,
    /// The user opened or closed a file, so none opens by itself any more.
    chosen: bool,
    /// When the worktree had last been looked at, as of the last time the changes were asked for.
    asked: Option<Option<i64>>,
    /// An answer is on its way.
    waiting: bool,
}

/// The page of a worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct WorkerPage {
    /// Its id, for `Act`.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its colour.
    pub tone: Option<Tone>,
    /// What it is doing; `None` once it is closed.
    pub at_work: Option<AtWork>,
    /// Its to-do list.
    pub todos: Vec<Todo>,
    /// The task's number and title.
    pub job: Option<String>,
    /// Where its branch stands; `None` without a worktree, or before the first look.
    pub branch: Option<Branch>,
    /// What it changed since its branch began.
    pub changes: Changes,
    /// Its job and notes, when it is an area.
    pub area: Option<area::AreaPart>,
}

/// What a worker does right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AtWork {
    /// Whether it works.
    pub state: WorkerState,
    /// What it does, or what it asks, in one line.
    pub what: String,
    /// The request it cannot go on without, for `Act`.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub asks: Option<u64>,
}

/// One item of its to-do list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Todo {
    /// What to do.
    pub title: String,
    /// Where it stands.
    pub step: Step,
}

/// Where a worker's branch stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Branch {
    /// Its name.
    pub name: String,
    /// What is on it, such as "3 commits, 1 not pushed".
    pub holds: String,
    /// Its pull request, such as "#42, open".
    pub pull_request: Option<String>,
    /// The address of the pull request.
    pub url: Option<String>,
}

/// What a worker changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Changes {
    /// Not known yet.
    Loading,
    /// They cannot be shown.
    Refused {
        /// Why.
        why: String,
    },
    /// The files.
    Files {
        /// The branch they are compared with.
        base: String,
        /// In git's order.
        files: Vec<ChangedFile>,
        /// How many more there are.
        omitted: u32,
        /// Lines added in all of them.
        added: u32,
        /// Lines taken away.
        removed: u32,
        /// A newer answer is on its way.
        stale: bool,
    },
}

/// One changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ChangedFile {
    /// Its path as it is, for `Act`.
    pub path: String,
    /// Its path to show, with the old one for a moved file.
    pub name: String,
    /// What happened to it, when it was not simply changed: "new", "removed", "moved".
    pub what: Option<String>,
    /// Lines added.
    pub added: u32,
    /// Lines taken away.
    pub removed: u32,
    /// It is still there to be opened.
    pub there: bool,
    /// Its stretches of lines, while it is open.
    pub stretches: Option<Vec<Stretch>>,
    /// Why there are no lines, or why not all: shown while it is open.
    pub note: Option<String>,
}

/// Changed lines that stand together, with the ones around them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Stretch {
    /// The number of its first line in the file as it is now.
    pub from: u32,
    /// The lines.
    pub lines: Vec<Line>,
}

impl Looking {
    /// The page of `agent`, if there is such a worker.
    pub fn new(agent: AgentId, snap: &Snapshot) -> Option<Self> {
        let tone = tone(snap, &agent)?;
        // An area that never had a job has no session yet.
        let name = match area::of(snap, &agent) {
            Some(area) => area.name.clone(),
            None => snap.agents.iter().find(|a| a.id == agent)?.name.clone(),
        };
        Some(Self {
            agent,
            known: (name, Some(tone)),
            changes: None,
            open: BTreeSet::new(),
            chosen: false,
            asked: None,
            waiting: false,
        })
    }

    /// Asks for the changes when they were never asked for, or the worktree was looked at since.
    /// One question at a time: a busy worker would otherwise be asked about over and over.
    pub fn wanted(&mut self, snap: &Snapshot) -> Option<Command> {
        let looked = info(snap, &self.agent).map(|i| i.checked_ms);
        let there = snap.agents.iter().any(|a| a.id == self.agent);
        if self.waiting || !there || self.asked == Some(looked) {
            return None;
        }
        (self.asked, self.waiting) = (Some(looked), true);
        Some(Command::Worktree(WorktreeCommand::LoadChanges {
            agent: self.agent.clone(),
        }))
    }

    /// The answer may never come, or what is known is old: asks again.
    pub fn ask_again(&mut self) {
        (self.asked, self.waiting) = (None, false);
    }

    /// Takes the changes in `event`, if they are this worker's.
    pub fn take_in(&mut self, event: &Event) {
        let Event::Worktree(WorktreeEvent::ChangesLoaded { agent, changes }) = event else {
            return;
        };
        if *agent != self.agent {
            return;
        }
        self.waiting = false;
        if let (Ok(diff), false) = (changes, self.chosen) {
            let mut left = OPEN_LINES;
            let first = diff.files.iter().map_while(|file| {
                left = left.checked_sub(count(file))?;
                Some(file.path.clone())
            });
            self.open = first.collect();
        }
        self.changes = Some(changes.clone());
    }

    /// Shows the lines of `path`, or hides them.
    pub fn toggle(&mut self, path: String) {
        self.chosen = true;
        if !self.open.remove(&path) {
            self.open.insert(path);
        }
    }
}

/// How many lines `file` takes when it is open.
fn count(file: &FileChange) -> usize {
    match &file.content {
        FileContent::Lines { hunks, .. } => hunks.iter().map(|h| h.lines.len()).sum(),
        _ => 0,
    }
}

fn info<'a>(snap: &'a Snapshot, agent: &AgentId) -> Option<&'a WorktreeInfo> {
    snap.worktrees.iter().find(|w| w.agent == *agent)
}

/// The page for `looking`.
pub fn view(snap: &Snapshot, looking: &Looking) -> WorkerPage {
    let agent = snap
        .agents
        .iter()
        .find(|a| a.id == looking.agent && a.status != AgentStatus::Done);
    let area = area::of(snap, &looking.agent);
    let row = match area {
        Some(area) => Some(area::row(snap, area)),
        None => agent.and_then(|a| side::worker(snap, a)),
    };
    let state = row.as_ref().map(|r| r.state);
    let todos = snap
        .todos
        .iter()
        .filter(|t| t.created_by.as_ref() == Some(&looking.agent))
        .map(|t| Todo {
            title: visible(&t.subject),
            step: side::step(t.status, state),
        });
    let task = agent.and_then(|a| a.task);
    let task = task.and_then(|id| snap.tasks.iter().find(|t| t.id == id));
    WorkerPage {
        id: looking.agent.0.clone(),
        // An area can get another name while its page is open.
        name: area.map_or_else(|| looking.known.0.clone(), |a| visible(&a.name)),
        tone: looking.known.1,
        at_work: row.map(|row| AtWork {
            state: row.state,
            what: visible(match row.state {
                WorkerState::Need | WorkerState::Bad => &row.job,
                WorkerState::Run | WorkerState::Idle => &row.now,
            }),
            asks: row.asks,
        }),
        todos: todos.collect(),
        job: task.map(|t| format!("#{} {}", t.id.0, visible(&t.title))),
        branch: agent.and_then(|a| branch(snap, a)),
        changes: changes(looking),
        area: area.map(|a| area::part(snap, a)),
    }
}

fn branch(snap: &Snapshot, agent: &Agent) -> Option<Branch> {
    let tree = agent.worktree.as_ref()?;
    let info = info(snap, &agent.id);
    let some = |n: u32, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let mut holds = Vec::new();
    if let Some(info) = info {
        holds.extend(info.sync.and_then(|s| some(s.ahead, "commit", "commits")));
        holds.extend(
            info.unpushed
                .and_then(|n| some(n, "not pushed", "not pushed")),
        );
        let dirty = info.changes.is_some_and(|c| !c.is_clean());
        holds.extend(dirty.then(|| "changes not committed".to_owned()));
        let behind = info.sync.and_then(|s| some(s.behind, "commit", "commits"));
        holds.extend(behind.map(|n| format!("{n} behind {}", visible(&info.base))));
        if holds.is_empty() && info.sync.is_some() {
            holds.push(format!("nothing that {} lacks", visible(&info.base)));
        }
    }
    let pr = match info.map(|i| &i.pr) {
        Some(PrLookup::Found(pr)) => Some(pr),
        _ => None,
    };
    Some(Branch {
        name: visible(&tree.branch),
        holds: holds.join(", "),
        pull_request: pr.map(|pr| {
            let state = match pr.state {
                PrState::Open => "open",
                PrState::Merged => "merged",
                PrState::Closed => "closed without merging",
            };
            format!("#{}, {state}", pr.number)
        }),
        url: pr.map(|pr| pr.url.clone()),
    })
}

fn changes(looking: &Looking) -> Changes {
    match &looking.changes {
        None => Changes::Loading,
        Some(Err(ChangesError::NoWorktree)) => Changes::Refused {
            why: "It has no copy of the code of its own, or that folder is gone.".into(),
        },
        Some(Err(ChangesError::Failed { reason })) => Changes::Refused {
            why: visible(reason),
        },
        Some(Ok(diff)) => Changes::Files {
            base: visible(&diff.base),
            files: diff
                .files
                .iter()
                .map(|f| changed(f, looking.open.contains(&f.path)))
                .collect(),
            omitted: diff.files_omitted,
            added: diff.added,
            removed: diff.removed,
            stale: looking.waiting,
        },
    }
}

fn changed(file: &FileChange, open: bool) -> ChangedFile {
    let name = match &file.old_path {
        Some(old) => format!("{} → {}", visible(old), visible(&file.path)),
        None => visible(&file.path),
    };
    let what = match file.kind {
        ChangeKind::Added => Some("new"),
        ChangeKind::Modified => None,
        ChangeKind::Deleted => Some("removed"),
        ChangeKind::Renamed => Some("moved"),
        ChangeKind::TypeChanged => Some("now another kind of file"),
    };
    let (stretches, note) = match &file.content {
        FileContent::Lines { hunks, cut } => {
            let stretches: Vec<_> = hunks
                .iter()
                .map(|hunk| Stretch {
                    from: hunk.new_start,
                    lines: hunk
                        .lines
                        .iter()
                        .map(|l| Line {
                            change: match l.kind {
                                LineKind::Context => None,
                                LineKind::Added => Some(Change::Add),
                                LineKind::Removed => Some(Change::Del),
                            },
                            text: visible(&l.text) + if l.cut { "…" } else { "" },
                        })
                        .collect(),
                })
                .collect();
            let note = match (hunks.is_empty(), cut) {
                (_, true) => Some("There are more changed lines than fit here."),
                (true, _) if file.kind == ChangeKind::Renamed => {
                    Some("Moved, with nothing changed in it.")
                }
                (true, _) => Some("No line of it changed: it is empty, or only its rights did."),
                _ => None,
            };
            (stretches, note)
        }
        FileContent::Binary => (Vec::new(), Some("It is not text.")),
        FileContent::TooLarge => (Vec::new(), Some("It is too large to show here.")),
        FileContent::Omitted => (
            Vec::new(),
            Some("The files before it took all the room there is."),
        ),
    };
    ChangedFile {
        path: file.path.clone(),
        name,
        what: what.map(Into::into),
        added: file.added,
        removed: file.removed,
        there: file.kind != ChangeKind::Deleted,
        stretches: open.then_some(stretches),
        note: note.filter(|_| open).map(Into::into),
    }
}

#[cfg(test)]
mod tests {
    use dovetail_api::worktree::{DiffLine, Hunk};

    use super::*;

    fn sample() -> (Snapshot, AgentId) {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let snap = mock.state().clone();
        let worker = snap.agents.iter().find(|a| a.worktree.is_some());
        let id = worker.expect("a worker").id.clone();
        (snap, id)
    }

    fn file(path: &str, lines: usize) -> FileChange {
        let line = DiffLine {
            kind: LineKind::Added,
            text: "<b>\u{202e}x".into(),
            cut: false,
        };
        FileChange {
            path: path.into(),
            old_path: None,
            kind: ChangeKind::Modified,
            added: lines.try_into().expect("few lines"),
            removed: 0,
            content: FileContent::Lines {
                hunks: vec![Hunk {
                    old_start: 1,
                    new_start: 1,
                    lines: vec![line; lines],
                }],
                cut: false,
            },
        }
    }

    fn loaded(agent: &AgentId, files: Vec<FileChange>) -> Event {
        Event::Worktree(WorktreeEvent::ChangesLoaded {
            agent: agent.clone(),
            changes: Ok(WorktreeDiff {
                base: "main".into(),
                files,
                files_omitted: 0,
                added: 0,
                removed: 0,
            }),
        })
    }

    fn opened(looking: &Looking) -> Vec<(String, bool)> {
        let Changes::Files { files, .. } = changes(looking) else {
            panic!("no files");
        };
        let one = |f: ChangedFile| (f.path, f.stretches.is_some());
        files.into_iter().map(one).collect()
    }

    /// A worker may change thousands of lines, and the page must stay small. What the user
    /// opened or closed stays so when the changes are read again.
    #[test]
    fn only_open_files_take_their_lines_to_the_page() {
        let (snap, id) = sample();
        let mut looking = Looking::new(id.clone(), &snap).expect("a worker");
        let files = || vec![file("a", 150), file("b", 100), file("c", 1)];
        looking.take_in(&loaded(&AgentId("somebody else".into()), files()));
        assert_eq!(changes(&looking), Changes::Loading);

        looking.take_in(&loaded(&id, files()));
        let is = |a, b, c| [("a".into(), a), ("b".into(), b), ("c".into(), c)];
        assert_eq!(opened(&looking), is(true, false, false));
        looking.toggle("a".into());
        looking.toggle("c".into());
        looking.take_in(&loaded(&id, files()));
        assert_eq!(opened(&looking), is(false, false, true));

        let Changes::Files { files, .. } = changes(&looking) else {
            panic!("no files");
        };
        let stretches = files[2].stretches.as_ref().expect("open");
        assert_eq!(stretches[0].lines[0].text, "<b>⟨U+202E⟩x");
    }

    /// The core is asked once for each look at the worktree, not on every event of a busy worker.
    #[test]
    fn changes_are_asked_for_again_only_after_a_new_look() {
        let (mut snap, id) = sample();
        let mut looking = Looking::new(id.clone(), &snap).expect("a worker");
        assert!(looking.wanted(&snap).is_some());
        assert!(looking.wanted(&snap).is_none());
        looking.take_in(&loaded(&id, Vec::new()));
        assert!(looking.wanted(&snap).is_none());

        let look = Command::Worktree(WorktreeCommand::Refresh);
        let mut core = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        core.handle(look);
        snap.worktrees = core.state().worktrees.clone();
        assert!(looking.wanted(&snap).is_some());

        // Closed: nothing is left to ask about, and its page says so.
        looking.ask_again();
        snap.agents.retain(|a| a.id != id);
        assert!(looking.wanted(&snap).is_none());
        let page = view(&snap, &looking);
        assert_eq!((page.at_work, page.branch), (None, None));
    }
}
