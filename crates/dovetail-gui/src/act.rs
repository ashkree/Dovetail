//! Everything the user can do in the page, as one list, and what each one does. Every key and
//! press becomes an [`Act`]. Only the user's own messages reach an agent as messages:
//! [`Act::Say`], and [`Act::TalkAbout`] for words on an open question. Answering is direct.

use dovetail_api::agent::{Agent, AgentCommand, AgentId, AgentKind, AgentStatus};
use dovetail_api::app::AppCommand;
use dovetail_api::conversation::{Attachment, ConversationCommand};
use dovetail_api::idea::IdeaId;
use dovetail_api::inbox::{
    InboxCommand, InboxId, InboxItem, InboxKind, PermissionAnswer, QuestionAnswer,
};
use dovetail_api::project::{ProjectCommand, ProjectId};
use dovetail_api::research::{Evidence, ProposalKind};
use dovetail_api::task::TaskId;
use dovetail_api::worktree::WorktreeCommand;
use dovetail_api::{Command, Snapshot};
use serde::{Deserialize, Serialize};

use crate::direct::{self, Direct};
use crate::format::is_web_link;
use crate::host::{HostView, Runner, Target};
use crate::state::State;
use crate::view::{
    Answer, Opened, Question, Shown, board, file, idea, page, report, round, worker,
};

/// Something the user did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Act {
    /// Send a message to an agent.
    Say {
        /// The agent.
        agent: String,
        /// The message, as typed.
        text: String,
    },
    /// Show an agent's chat.
    OpenChat {
        /// The agent; `None` for the project's coordinator.
        agent: Option<String>,
    },
    /// Load the messages before the ones that are loaded.
    LoadOlder {
        /// Whose chat.
        agent: String,
    },
    /// Open a link from a message in the browser.
    OpenLink {
        /// The address.
        url: String,
    },
    /// Show a permission request or a question on the page.
    OpenItem {
        /// The inbox item.
        #[cfg_attr(test, ts(type = "number"))]
        item: u64,
    },
    /// Close the page.
    ClosePage {
        /// It makes way for the chat, where its question is being talked about.
        talking: bool,
    },
    /// Pick the answer to a question. The pick that leaves none of a round open sends them all.
    Pick {
        /// The id of the project it was asked in.
        project: String,
        /// The question.
        #[cfg_attr(test, ts(type = "number"))]
        item: u64,
        /// The answer.
        pick: Pick,
    },
    /// Send what is picked, taking the recommended answer for the rest of the round.
    Agree {
        /// The id of the project it was asked in.
        project: String,
        /// A question of the round.
        #[cfg_attr(test, ts(type = "number"))]
        item: u64,
    },
    /// Say something about a question, which stays open. Like [`Act::Say`], this is a message
    /// of the user's.
    TalkAbout {
        /// The id of the project it was asked in.
        project: String,
        /// The question.
        #[cfg_attr(test, ts(type = "number"))]
        item: u64,
        /// What the user wrote, or what the button they pressed says.
        text: String,
    },
    /// Take one question away without an answer. The page asks before it sends this.
    Dismiss {
        /// The id of the project it was asked in.
        project: String,
        /// The question.
        #[cfg_attr(test, ts(type = "number"))]
        item: u64,
    },
    /// Put the message box on a question, or take it off.
    Subject {
        /// The question.
        #[cfg_attr(test, ts(type = "number"))]
        item: u64,
        /// Whether what is written is about it.
        on: bool,
    },
    /// Answer a permission request.
    Decide {
        /// The id of the project it was asked in.
        project: String,
        /// The inbox item.
        #[cfg_attr(test, ts(type = "number"))]
        item: u64,
        /// The answer.
        decision: Decision,
    },
    /// Show a research task on the page: its report, or how far it is.
    OpenReport {
        /// The task.
        #[cfg_attr(test, ts(type = "number"))]
        task: i64,
    },
    /// Show a worker on the page: its job, its steps and its changes.
    OpenWorker {
        /// The worker.
        agent: String,
    },
    /// Show an idea: its chat, and its page beside it.
    OpenIdea {
        /// The idea.
        #[cfg_attr(test, ts(type = "number"))]
        idea: i64,
        /// Its page too: not where that would lie over the chat.
        page: bool,
    },
    /// Show the lines of a file that the worker on the page changed, or hide them.
    ShowChange {
        /// The file.
        path: String,
    },
    /// Read the changes of the worker on the page again.
    LookAgain,
    /// Read what a number in the report, or a row among its sources, stands for.
    ReadCite {
        /// The finding or source, as `F3` or `S12`.
        cite: String,
    },
    /// Open all of a finding or a source on the report's page.
    ReadWhole {
        /// Which; `None` goes back to the report.
        cite: Option<String>,
    },
    /// Take the report off the message box.
    DropAbout,
    /// Show a file that somebody named, as read-only text.
    OpenFile {
        /// Who named it: a relative name starts in their folder.
        agent: String,
        /// The name, as written.
        path: String,
        /// The first line meant.
        from: Option<u32>,
        /// The last line meant.
        to: Option<u32>,
    },
    /// Show other lines of the file on the page.
    FileFrom {
        /// The first of them, counted from one.
        line: u32,
    },
    /// Show a task, the goals, the usage limits or the settings on the page.
    OpenBoard {
        /// Which.
        board: board::Board,
    },
    /// Do something that needs no agent.
    Direct {
        /// The id of the project it is for.
        project: String,
        /// What.
        what: Direct,
    },
    /// Put the picture that was copied beside the message box.
    Paste {
        /// Whose message box.
        agent: String,
    },
    /// Put what a pasted path or a dropped file names beside the message box if it is a picture.
    /// Any other text comes back, for the box.
    PasteText {
        /// Whose message box.
        agent: String,
        /// The text, or the file's path.
        text: String,
    },
    /// Take a picture off the message box.
    DropPicture {
        /// Whose message box.
        agent: String,
        /// Its place, counted from zero.
        at: u32,
    },
    /// Go to the next thing that waits for an answer.
    Next,
    /// Stop an agent's turn.
    Stop {
        /// The agent.
        agent: String,
    },
    /// Put text on the clipboard.
    Copy {
        /// The text.
        text: String,
    },
    /// Go to Home. Like the next two, it asks first when that would cut off an agent.
    OpenHome,
    /// Open another project in this window.
    OpenProject {
        /// Its id.
        id: String,
    },
    /// Close the window.
    CloseWindow,
    /// The user's yes to the question that one of the three above asked.
    LeaveAnyway {
        /// Where they were going.
        to: Way,
    },
    /// The user's yes to opening a project with a message that Home's agent wrote. They have
    /// seen the text.
    OpenWithMessage {
        /// The project's id.
        id: String,
        /// The message for its coordinator.
        text: String,
    },
    /// Add a folder as a project.
    AddFolder {
        /// The folder, as typed: `~` is the home folder.
        path: String,
    },
    /// Make a new project.
    CreateProject {
        /// Its name.
        name: String,
        /// Only for research: it has no code.
        research: bool,
        /// Its folder, if it has one.
        path: Option<String>,
    },
}

/// The answer to a permission request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Decision {
    /// Yes, this once.
    Allow,
    /// Yes, and add the offered rule.
    Always,
    /// No.
    Deny {
        /// Why, for the agent.
        why: Option<String>,
    },
}

/// The answer picked for a question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Pick {
    /// One of its options.
    Option {
        /// Its number, counted from one.
        number: u32,
    },
    /// The user's own words.
    Own {
        /// The words.
        text: String,
    },
}

/// A way out of what this window has open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "way", rename_all = "snake_case")]
pub enum Way {
    /// To Home.
    Home,
    /// To another project.
    Project {
        /// Its id.
        id: String,
    },
    /// Closing the window.
    Close,
}

/// What an [`Act`] asks for beyond changing what is [`Shown`].
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// A command for the core.
    Send(Command),
    /// Another core.
    Open(Target),
    /// A message for the project that [`Effect::Open`] leads to, once it is open.
    SendFirst(FirstMessage),
    /// Something for the page.
    Tell(Answer),
    /// The window closes.
    Close,
}

/// The message a project opens with, on its way there. The loop sends it once, or not at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstMessage {
    /// The project it is for.
    pub project: ProjectId,
    /// The message, for its coordinator.
    pub text: String,
}

/// Carries out `act`: changes what is shown, and returns the rest. `host`: who would stop with
/// the core.
pub fn perform(act: Act, state: &State, host: &HostView, shown: &mut Shown) -> Vec<Effect> {
    match act {
        Act::Say { agent, text } => {
            let agent = AgentId(agent);
            let pictures = shown.send_pictures(&agent);
            vec![Effect::Send(prompt(agent, text, pictures))]
        }
        Act::OpenChat { agent } => {
            shown.chat = agent.map(AgentId);
            // One chat never shows twice.
            if shown.worker.as_ref().map(|w| &w.agent) == shown.chat.as_ref() {
                shown.worker = None;
            }
            Vec::new()
        }
        Act::OpenIdea { idea, page } => idea::open(IdeaId(idea), page, state.snap(), shown),
        Act::OpenItem { item } => {
            open(InboxId(item), state.snap(), shown);
            Vec::new()
        }
        // A file lies over what was on the page, which comes back.
        Act::ClosePage { .. } if shown.file.is_some() => {
            shown.file = None;
            Vec::new()
        }
        Act::ClosePage { talking } if shown.report.as_ref().is_some_and(|r| !r.away) => {
            match shown.report.as_mut().filter(|_| talking) {
                Some(report) => report.away = true,
                None => shown.report = None,
            }
            Vec::new()
        }
        Act::ClosePage { .. } if shown.worker.is_some() => {
            shown.worker = None;
            Vec::new()
        }
        Act::ClosePage { .. } if shown.board.is_some() => {
            shown.board = None;
            Vec::new()
        }
        Act::ClosePage { .. } if idea::on_page(state.snap(), shown).is_some() => {
            shown.idea_away = true;
            Vec::new()
        }
        Act::ClosePage { talking } => {
            // The chat is what the page makes way for.
            shown.idea_away |= talking;
            let on_page = round::current(state.snap(), shown);
            shown.aside = on_page.map(|q| q.id).filter(|_| talking);
            shown.page = None;
            shown.round = None;
            Vec::new()
        }
        Act::Pick {
            project,
            item,
            pick: picked,
        } => pick(&project, InboxId(item), picked, state.snap(), shown),
        Act::Agree { project, item } => agree(&project, InboxId(item), state.snap(), shown),
        Act::TalkAbout {
            project,
            item,
            text,
        } => talk(&project, InboxId(item), &text, state.snap(), shown),
        Act::Dismiss { project, item } => dismiss(&project, InboxId(item), state.snap(), shown),
        Act::Subject { item, on } => {
            subject(InboxId(item), on, state.snap(), shown);
            Vec::new()
        }
        Act::Decide {
            project,
            item,
            decision,
        } => decide(&project, InboxId(item), decision, state.snap(), shown),
        Act::OpenReport { task } => open_report(TaskId(task), state.snap(), shown),
        Act::OpenWorker { agent } => open_worker(AgentId(agent), state.snap(), shown),
        Act::ShowChange { path } => {
            if let Some(worker) = &mut shown.worker {
                worker.toggle(path);
            }
            Vec::new()
        }
        Act::LookAgain => match &mut shown.worker {
            Some(worker) => {
                worker.ask_again();
                vec![look()]
            }
            None => Vec::new(),
        },
        Act::ReadCite { cite } => {
            let report = shown.report.as_mut().zip(Evidence::parse(&cite));
            let load = report.and_then(|(report, cite)| report.look(cite));
            load.map(Effect::Send).into_iter().collect()
        }
        Act::ReadWhole { cite } => {
            let cite = cite.as_deref().and_then(Evidence::parse);
            let load = shown.report.as_mut().and_then(|report| report.whole(cite));
            load.map(Effect::Send).into_iter().collect()
        }
        Act::DropAbout => {
            if let Some(report) = &mut shown.report {
                report.about = false;
            }
            // Away, it was only there to be talked about.
            shown.report = shown.report.take().filter(|r| !r.away);
            Vec::new()
        }
        Act::OpenFile {
            agent,
            path,
            from,
            to,
        } => {
            let lines = from.map(|from| (from, to.unwrap_or(from).max(from)));
            let (looking, load) = file::Looking::new(AgentId(agent), path, lines);
            shown.file = Some(looking);
            vec![Effect::Send(load)]
        }
        Act::FileFrom { line } => {
            if let Some(looking) = &mut shown.file {
                looking.show_from(line);
            }
            Vec::new()
        }
        Act::OpenBoard { board } => board::open(board, state.snap(), shown),
        Act::Direct { project, what } => {
            if !here(&project, state.snap()) {
                return gone("project");
            }
            direct::perform(what, state.snap(), shown)
        }
        Act::Paste { agent } => vec![Effect::Send(Command::App(AppCommand::Paste {
            agent: AgentId(agent),
        }))],
        Act::PasteText { agent, text } => {
            vec![Effect::Send(Command::App(AppCommand::PasteText {
                agent: AgentId(agent),
                text,
            }))]
        }
        Act::DropPicture { agent, at } => {
            shown.drop_picture(&AgentId(agent), at);
            Vec::new()
        }
        Act::Next => next(state.snap(), shown),
        Act::Stop { agent } => stop(AgentId(agent), state.snap()),
        Act::LoadOlder { agent } => {
            let agent = AgentId(agent);
            let loaded = state.snap().conversations.get(&agent);
            let before = loaded.and_then(|tail| tail.entries.first()).map(|e| e.id);
            vec![Effect::Send(Command::Conversation(
                ConversationCommand::Load { agent, before },
            ))]
        }
        Act::OpenLink { url } if is_web_link(&url) => {
            vec![Effect::Send(Command::App(AppCommand::OpenExternal { url }))]
        }
        Act::OpenLink { .. } => Vec::new(),
        Act::Copy { text } => vec![Effect::Send(Command::App(AppCommand::Copy { text }))],
        Act::OpenHome => leave(Way::Home, state.snap(), host, shown),
        Act::OpenProject { id } => leave(Way::Project { id }, state.snap(), host, shown),
        Act::CloseWindow => leave(Way::Close, state.snap(), host, shown),
        Act::LeaveAnyway { to } => go(to, shown),
        // Home's agent is at work when it asks this, so the yes covers leaving it too.
        Act::OpenWithMessage { id, text } => {
            let project = ProjectId(id.clone());
            let mut effects = go(Way::Project { id }, shown);
            effects.push(Effect::SendFirst(FirstMessage { project, text }));
            effects
        }
        Act::AddFolder { path } => {
            let path = path.trim().into();
            vec![Effect::Send(Command::Project(ProjectCommand::Register {
                path,
            }))]
        }
        Act::CreateProject {
            name,
            research,
            path,
        } => {
            let path = path.map(Into::into);
            let (working_dir, repo) = if research { (path, None) } else { (None, path) };
            vec![Effect::Send(Command::Project(ProjectCommand::Create {
                name,
                account: None,
                working_dir,
                repo,
            }))]
        }
    }
}

/// Puts a research task on the page. The one that is there, or made way for the chat, keeps
/// what has been read of it.
fn open_report(task: TaskId, snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    if !snap.tasks.iter().any(|t| t.id == task) {
        return gone("research");
    }
    (shown.page, shown.round, shown.aside, shown.file) = (None, None, None, None);
    (shown.worker, shown.board) = (None, None);
    let report = shown.report.take().filter(|r| r.task == task);
    let mut report = report.unwrap_or_else(|| report::Reading::new(task));
    report.away = false;
    shown.report = Some(report);
    Vec::new()
}

/// Has the core look at the workers' branches and pull requests. What each changed is asked for
/// by the loop, now and when this has found something.
fn look() -> Effect {
    Effect::Send(Command::Worktree(WorktreeCommand::Refresh))
}

/// Puts a worker on the page. The one that is there keeps what has been read of it.
fn open_worker(agent: AgentId, snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    let same = shown.worker.take().filter(|w| w.agent == agent);
    let Some(looking) = same.or_else(|| worker::Looking::new(agent, snap)) else {
        return vec![Effect::Tell(Answer::Failed {
            message: "That worker is closed.".into(),
        })];
    };
    (shown.page, shown.round, shown.aside) = (None, None, None);
    (shown.report, shown.file, shown.board) = (None, None, None);
    // Its chat is on its page now, and the coordinator's is back in its place.
    shown.chat = shown.chat.take().filter(|chat| *chat != looking.agent);
    shown.worker = Some(looking);
    vec![look()]
}

fn open(item: InboxId, snap: &Snapshot, shown: &mut Shown) {
    // A proposal is about a research task, and is answered on its page.
    let proposed = snap.inbox.iter().find_map(|i| match &i.kind {
        InboxKind::Proposal { task, .. } if i.id == item => Some(*task),
        _ => None,
    });
    if let Some(task) = proposed {
        // A task that is gone puts nothing on the page; `n` still moves on.
        open_report(task, snap, shown);
        shown.at = Some(item);
        return;
    }
    if page::permission(snap, item).is_some() {
        shown.round = None;
    } else if let Some(question) = round::question(snap, item) {
        let ids: Vec<_> = round::together(snap, question)
            .iter()
            .map(|q| q.id)
            .collect();
        shown.seen.extend(&ids);
        // Another of the same round keeps what is known about the ones that are gone.
        let same = |o: &Opened| o.items.contains(&item);
        if !shown.round.as_ref().is_some_and(same) {
            shown.round = Some(Opened {
                agent: question.agent.clone(),
                items: ids,
            });
        }
        shown.aside = None;
    } else {
        return;
    }
    (shown.report, shown.worker, shown.file) = (None, None, None);
    shown.board = None;
    shown.page = Some(item);
    shown.at = Some(item);
    shown.seen.insert(item);
}

/// What is said for an answer to something that is gone, or that was asked in another project.
fn gone(what: &str) -> Vec<Effect> {
    vec![Effect::Tell(Answer::Failed {
        message: format!("That {what} is gone: it was answered or withdrawn."),
    })]
}

/// Whether `project` is the open one: every project counts its items from one.
fn here(project: &str, snap: &Snapshot) -> bool {
    snap.project.as_ref().map_or("", |p| p.id.0.as_str()) == project
}

/// Answers `item`, and shows the next request of the same agent. One that is gone, or that was
/// asked in another project, gets no answer.
fn decide(
    project: &str,
    item: InboxId,
    decision: Decision,
    snap: &Snapshot,
    shown: &mut Shown,
) -> Vec<Effect> {
    if let Some(kind) = proposal(snap, item).filter(|_| here(project, snap)) {
        return answer_proposal(item, kind, decision);
    }
    let found = page::permission(snap, item).filter(|_| here(project, snap));
    let Some(found) = found else {
        return gone("request");
    };
    let answer = match decision {
        Decision::Allow => PermissionAnswer::Allow,
        Decision::Always => {
            // Without a rule to add, this would quietly be a plain yes.
            let offered = matches!(
                &found.kind,
                InboxKind::Permission { suggestions, .. } if !suggestions.is_empty()
            );
            if !offered {
                return Vec::new();
            }
            PermissionAnswer::AllowAlways
        }
        Decision::Deny { why } => PermissionAnswer::Deny {
            message: why.map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()),
        },
    };
    shown.page = None;
    if let Some(next) = page::next_from(snap, &found.agent, item) {
        open(next, snap, shown);
    }
    vec![Effect::Send(Command::Inbox(
        InboxCommand::AnswerPermission { item, answer },
    ))]
}

/// Whether the proposal `item` still waits, and for what.
fn proposal(snap: &Snapshot, item: InboxId) -> Option<ProposalKind> {
    snap.inbox.iter().find_map(|i| match &i.kind {
        InboxKind::Proposal { kind, .. } if i.id == item => Some(*kind),
        _ => None,
    })
}

/// The yes or no to a proposed idea or decision, as the terminal app's `y`, `A` and `d`. An
/// idea can also be accepted as the next round of research.
fn answer_proposal(item: InboxId, kind: ProposalKind, decision: Decision) -> Vec<Effect> {
    let answer = match decision {
        Decision::Allow => PermissionAnswer::Allow,
        Decision::Always if kind == ProposalKind::Idea => PermissionAnswer::AllowAlways,
        Decision::Always => return Vec::new(),
        Decision::Deny { .. } => PermissionAnswer::Deny { message: None },
    };
    vec![Effect::Send(Command::Inbox(
        InboxCommand::AnswerPermission { item, answer },
    ))]
}

/// Picks an answer. In a round, the page goes to the next question without one; when there is
/// none, all are sent as one message.
fn pick(
    project: &str,
    item: InboxId,
    pick: Pick,
    snap: &Snapshot,
    shown: &mut Shown,
) -> Vec<Effect> {
    let found = round::question(snap, item).filter(|_| here(project, snap));
    let Some(question) = found else {
        return gone("question");
    };
    let answer = match pick {
        Pick::Option { number } => {
            let place = usize::try_from(number).ok().and_then(|n| n.checked_sub(1));
            place
                .and_then(|n| question.options.get(n))
                .map(|o| o.label.clone())
        }
        Pick::Own { text } => Some(text.trim().to_owned()).filter(|t| !t.is_empty()),
    };
    let Some(answer) = answer else {
        return Vec::new();
    };
    shown.picks.insert(item, answer);
    let together = round::together(snap, question);
    // The next one without an answer, from this one on and then from the first.
    let after = together.iter().filter(|q| q.id > item);
    let next = after
        .chain(&together)
        .find(|q| !shown.picks.contains_key(&q.id));
    match next {
        Some(next) => {
            open(next.id, snap, shown);
            Vec::new()
        }
        None => send(&together, snap, shown),
    }
}

/// Takes the recommended answer for every question of the round without a pick, and sends. When
/// one of them recommends none, nothing happens: the page offers no button for it then.
fn agree(project: &str, item: InboxId, snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    let found = round::question(snap, item).filter(|_| here(project, snap));
    let Some(question) = found else {
        return gone("question");
    };
    let together = round::together(snap, question);
    let mut rest = Vec::new();
    for q in together.iter().filter(|q| !shown.picks.contains_key(&q.id)) {
        let Some(option) = round::recommended(q) else {
            return Vec::new();
        };
        rest.push((q.id, option.label.clone()));
    }
    shown.picks.extend(rest);
    send(&together, snap, shown)
}

/// Sends the picked answers to `questions`, one message for all, and closes the page or shows
/// what else the same agent asks. The picks stay: if the core will not take them, nothing has to
/// be picked again.
fn send(questions: &[&InboxItem], snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    let answers: Vec<_> = questions
        .iter()
        .filter_map(|q| {
            Some(QuestionAnswer {
                item: q.id,
                text: shown.picks.get(&q.id)?.clone(),
            })
        })
        .collect();
    let Some(first) = questions.first() else {
        return Vec::new();
    };
    let command = match (first.round, answers.as_slice()) {
        (None, [one]) => InboxCommand::AnswerQuestion {
            item: one.item,
            text: one.text.clone(),
        },
        _ => InboxCommand::AnswerRound { answers },
    };
    onward(questions, snap, shown);
    vec![Effect::Send(Command::Inbox(command))]
}

/// Leaves the questions that are `done` with: closes the page, or shows what else their agent
/// asks. They are still in `snap`, as the core has not heard of it yet.
fn onward(done: &[&InboxItem], snap: &Snapshot, shown: &mut Shown) {
    shown.page = None;
    shown.round = None;
    let left = |i: &&InboxItem| {
        matches!(i.kind, InboxKind::Question { .. })
            && done.iter().all(|q| {
                q.agent == i.agent && q.id != i.id && (q.round.is_none() || q.round != i.round)
            })
    };
    if let Some(next) = page::waiting(snap).into_iter().find(left) {
        open(next.id, snap, shown);
    }
}

/// Takes one question away. The others of its round stay, with what is picked for them, and the
/// page goes to the next of them.
fn dismiss(project: &str, item: InboxId, snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    let found = round::question(snap, item).filter(|_| here(project, snap));
    let Some(question) = found else {
        return gone("question");
    };
    shown.picks.remove(&item);
    // Gone by the user's own hand, so the page does not report it.
    if let Some(opened) = &mut shown.round {
        opened.items.retain(|id| *id != item);
    }
    let mut others = round::together(snap, question);
    others.retain(|q| q.id != item);
    let unpicked = |q: &&&InboxItem| !shown.picks.contains_key(&q.id);
    let from_here = || {
        let after = others.iter().filter(|q| q.id > item);
        after.chain(&others)
    };
    let next = from_here().find(unpicked).or_else(|| from_here().next());
    match next.map(|q| q.id) {
        Some(next) => open(next, snap, shown),
        None => onward(&[question], snap, shown),
    }
    vec![Effect::Send(Command::Inbox(InboxCommand::Dismiss { item }))]
}

/// Sends `text` as the user's words about a question, and shows the chat of who asked it.
fn talk(
    project: &str,
    item: InboxId,
    text: &str,
    snap: &Snapshot,
    shown: &mut Shown,
) -> Vec<Effect> {
    let found = round::question(snap, item).filter(|_| here(project, snap));
    let Some(question) = found else {
        return gone("question");
    };
    let text = text.trim().to_owned();
    if text.is_empty() {
        return Vec::new();
    }
    shown.chat = Some(question.agent.clone());
    shown.dropped.remove(&item);
    let attachments = shown.send_pictures(&question.agent);
    vec![Effect::Send(Command::Inbox(InboxCommand::TalkAbout {
        item,
        text,
        attachments,
    }))]
}

/// Puts the message box on a question, in the chat of who asked it, or takes it off.
fn subject(item: InboxId, on: bool, snap: &Snapshot, shown: &mut Shown) {
    if !on {
        shown.dropped.insert(item);
        shown.aside = shown.aside.filter(|aside| *aside != item);
        return;
    }
    if let Some(question) = round::question(snap, item) {
        shown.chat = Some(question.agent.clone());
        shown.dropped.remove(&item);
    }
}

/// Goes to what waits after what `n` went to last, and opens it on the page. A question also
/// brings the chat of who asked it, where it can be talked about.
fn next(snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    let waiting = page::waiting(snap);
    let after = |i: &&&InboxItem| shown.at.is_none_or(|at| i.id > at);
    let Some(item) = waiting.iter().find(after).or(waiting.first()).copied() else {
        // On Home, what waits in the projects is on the screen.
        if snap.started_at_home && !snap.cross_project_needs_you.is_empty() {
            return Vec::new();
        }
        if board::claims(snap) > 0 {
            return board::open(board::Board::Goals, snap, shown);
        }
        return vec![Effect::Tell(Answer::Note {
            title: "Nothing waits for you".into(),
            text: "No request and no question is open.".into(),
            waits: false,
        })];
    };
    if matches!(item.kind, InboxKind::Question { .. }) {
        shown.chat = Some(item.agent.clone());
        open(round::unanswered(snap, &shown.picks, item).id, snap, shown);
    } else {
        open(item.id, snap, shown);
    }
    Vec::new()
}

/// Stops `agent`'s turn, if it is in one.
fn stop(agent: AgentId, snap: &Snapshot) -> Vec<Effect> {
    let turn = |a: &Agent| matches!(a.status, AgentStatus::Working | AgentStatus::NeedsYou);
    if !snap.agents.iter().any(|a| a.id == agent && turn(a)) {
        return Vec::new();
    }
    vec![Effect::Send(Command::Agent(AgentCommand::Interrupt {
        agent,
    }))]
}

/// `text` as the user's message to `agent`.
pub fn prompt(agent: AgentId, text: String, attachments: Vec<Attachment>) -> Command {
    Command::Conversation(ConversationCommand::Prompt {
        agent,
        text,
        attachments,
        effort: None,
    })
}

/// Leaves for `to`, or asks first: a core that this window runs ends with it, and cuts off
/// whoever is working. A terminal app's core goes on, so leaving that one needs no question.
fn leave(to: Way, snap: &Snapshot, host: &HostView, shown: &mut Shown) -> Vec<Effect> {
    let ours = matches!(host, HostView::Connected { by: Runner::Window });
    // Already there: nothing ends.
    let stays = match &to {
        Way::Home => snap.started_at_home,
        Way::Project { id } => snap.project.as_ref().is_some_and(|p| p.id.0 == *id),
        Way::Close => false,
    };
    let working: Vec<String> = snap
        .agents
        .iter()
        .filter(|a| a.kind.is_session() && a.status == AgentStatus::Working)
        .map(called)
        .collect();
    if !ours || stays || working.is_empty() {
        return go(to, shown);
    }
    vec![Effect::Tell(Answer::Ask {
        question: may_i_leave(to, snap, &working),
    })]
}

fn go(to: Way, shown: &mut Shown) -> Vec<Effect> {
    *shown = Shown::default();
    vec![match to {
        Way::Home => Effect::Open(Target::Home),
        Way::Project { id } => Effect::Open(Target::Project(ProjectId(id))),
        Way::Close => Effect::Close,
    }]
}

/// What the page is told when the window goes to `target`. `snap` is the last project's.
pub fn leaving(target: &Target, snap: &Snapshot) -> Answer {
    let to = match target {
        Target::Project(id) => Way::Project { id: id.0.clone() },
        Target::Home | Target::Mock { .. } => Way::Home,
    };
    let name = name_of(&to, snap);
    Answer::Leaving { to, name }
}

/// What the user calls the place that `way` leads to.
fn name_of(way: &Way, snap: &Snapshot) -> String {
    match way {
        Way::Home => "Home".into(),
        Way::Project { id } => {
            let project = snap.projects.iter().find(|p| p.id.0 == *id);
            project.map_or_else(|| id.clone(), |p| p.name.clone())
        }
        Way::Close => String::new(),
    }
}

/// What the page calls `agent` in a sentence.
fn called(agent: &Agent) -> String {
    match agent.kind {
        AgentKind::Coordinator => "the coordinator".into(),
        AgentKind::Home => "Dovetail".into(),
        AgentKind::Ideate => "the chat about an idea".into(),
        _ => agent.name.clone(),
    }
}

fn may_i_leave(to: Way, snap: &Snapshot, working: &[String]) -> Question {
    let (them, it) = match working {
        [one] => (one.clone(), "it"),
        many => (format!("{} agents", many.len()), "them"),
    };
    let (what, yes) = match &to {
        Way::Home => ("Go Home".into(), "go Home"),
        Way::Project { .. } => (format!("Open {}", name_of(&to, snap)), "open it"),
        Way::Close => ("Close the window".into(), "close"),
    };
    let text = match working {
        [_] => "It is working now and stops in the middle. When you come back, it carries on \
                only after you write to it."
            .into(),
        [first @ .., last] => format!(
            "{} and {last} are working now and stop in the middle. When you come back, each \
             carries on only after you write to it.",
            capital(&first.join(", "))
        ),
        [] => String::new(),
    };
    Question {
        title: format!("{what} and stop {them}?"),
        text,
        message: None,
        yes: format!("Stop {it} and {yes}"),
        no: "Stay".into(),
        act: Act::LeaveAnyway { to },
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dovetail_api::agent::PermissionMode;
    use dovetail_api::app::Setting;
    use dovetail_api::app::{AppEvent, Paste};
    use dovetail_api::conversation::{ConversationEvent, EntryKind, ImageType};
    use dovetail_api::inbox::{OptionMark, QuestionOption};
    use dovetail_api::model::DriverKind;
    use dovetail_api::{Event, ServerMsg};

    /// The sample project with a request (1), a question (2) and a round (3 and 4).
    fn asking() -> Snapshot {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let mut snap = mock.state().clone();
        let agent = snap
            .agents
            .iter()
            .find(|a| a.kind == AgentKind::Coordinator)
            .expect("a coordinator")
            .id
            .clone();
        // At work, so that there is a turn to stop.
        for working in snap.agents.iter_mut().filter(|a| a.id == agent) {
            working.status = AgentStatus::Working;
        }
        let item = |id, round: Option<u64>, kind| InboxItem {
            id: InboxId(id),
            agent: agent.clone(),
            at_ms: 0,
            kind,
            title: None,
            options: Vec::new(),
            round: round.map(InboxId),
        };
        let question = |id, round| {
            let kind = InboxKind::Question {
                text: format!("Question {id}?"),
            };
            let mut item = item(id, round, kind);
            item.options = ["A", "B"]
                .map(|label| QuestionOption {
                    label: label.into(),
                    why: String::new(),
                    mark: None,
                })
                .into();
            item
        };
        let request = InboxKind::Permission {
            tool: "Bash".into(),
            input: serde_json::json!({"command": "ls"}),
            reason: None,
            suggestions: Vec::new(),
        };
        snap.inbox = vec![
            item(1, None, request),
            question(2, None),
            question(3, Some(3)),
            question(4, Some(3)),
        ];
        snap
    }

    fn state_of(snap: Snapshot) -> State {
        let mut state = State::default();
        state.receive(ServerMsg::Snapshot(snap));
        state
    }

    fn done(act: Act, state: &State, shown: &mut Shown) -> Vec<Effect> {
        perform(act, state, &HostView::Connecting, shown)
    }

    fn sent(effects: &[Effect]) -> Vec<Command> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Send(command) => Some(command.clone()),
                _ => None,
            })
            .collect()
    }

    /// The one after `after`, or the first.
    fn every_direct(after: Option<&Direct>) -> Option<Direct> {
        let word = || String::from("x");
        Some(match after {
            None => Direct::NewTask { title: word() },
            Some(Direct::NewTask { .. }) => Direct::RenameTask {
                task: 1,
                title: word(),
            },
            Some(Direct::RenameTask { .. }) => Direct::MoveTask { task: 1, up: true },
            Some(Direct::MoveTask { .. }) => Direct::FinishTask {
                task: 1,
                done: true,
            },
            Some(Direct::FinishTask { .. }) => Direct::StartWorker {
                task: 1,
                repo: Some(word()),
            },
            Some(Direct::StartWorker { .. }) => Direct::CloseWorker {
                agent: word(),
                sure: true,
            },
            Some(Direct::CloseWorker { .. }) => Direct::AreaNotes {
                area: 1,
                notes: word(),
                from: word(),
            },
            Some(Direct::AreaNotes { .. }) => Direct::StopJob { job: 1, sure: true },
            Some(Direct::StopJob { .. }) => Direct::CloseArea {
                area: 1,
                sure: true,
            },
            Some(Direct::CloseArea { .. }) => Direct::BuildSize {
                build: 1,
                size: dovetail_api::area::JobSize::SMALL,
            },
            Some(Direct::BuildSize { .. }) => Direct::MoveBuild { build: 1, up: true },
            Some(Direct::MoveBuild { .. }) => Direct::Good { build: 1 },
            Some(Direct::Good { .. }) => Direct::ChangeBuild {
                build: 1,
                words: word(),
            },
            Some(Direct::ChangeBuild { .. }) => Direct::TryBuild { build: 1 },
            Some(Direct::TryBuild { .. }) => Direct::StopTrying,
            Some(Direct::StopTrying) => Direct::StartIdea {
                text: word(),
                page: true,
            },
            Some(Direct::StartIdea { .. }) => Direct::SendIdea { idea: 1 },
            Some(Direct::SendIdea { .. }) => Direct::CloseIdea {
                idea: 1,
                sure: true,
            },
            Some(Direct::CloseIdea { .. }) => Direct::LookForMerge,
            Some(Direct::LookForMerge) => Direct::AddCriterion {
                goal: 1,
                text: word(),
            },
            Some(Direct::AddCriterion { .. }) => Direct::EditCriterion {
                criterion: 1,
                text: word(),
            },
            Some(Direct::EditCriterion { .. }) => Direct::RemoveCriterion {
                criterion: 1,
                sure: true,
            },
            Some(Direct::RemoveCriterion { .. }) => Direct::ApproveCriterion { criterion: 1 },
            Some(Direct::ApproveCriterion { .. }) => Direct::ReturnCriterion {
                criterion: 1,
                why: Some(word()),
            },
            Some(Direct::ReturnCriterion { .. }) => Direct::Model {
                agent: word(),
                model: word(),
                effort: None,
            },
            Some(Direct::Model { .. }) => Direct::OtherProgram {
                agent: word(),
                driver: DriverKind::Agy,
                model: word(),
                sure: true,
            },
            Some(Direct::OtherProgram { .. }) => Direct::May {
                agent: word(),
                mode: PermissionMode::Manual,
            },
            Some(Direct::May { .. }) => Direct::Handoff { agent: word() },
            Some(Direct::Handoff { .. }) => Direct::FreshStart {
                agent: word(),
                sure: true,
            },
            Some(Direct::FreshStart { .. }) => Direct::AddRepo { path: word() },
            Some(Direct::AddRepo { .. }) => Direct::Account { name: None },
            Some(Direct::Account { .. }) => Direct::Set {
                setting: Setting::MaxSlices(2),
            },
            Some(Direct::Set { .. }) => return None,
        })
    }

    /// One of each. A new act does not compile until it is in here. Each is for something that
    /// is there in [`asking`], so that what it would send is sent.
    fn every_act(snap: &Snapshot) -> Vec<Act> {
        let project = &snap.project.as_ref().expect("a project").id.0;
        let working = snap
            .agents
            .iter()
            .find(|a| a.status == AgentStatus::Working);
        let working = working.expect("an agent at work").id.0.clone();
        let word = || String::from("x");
        let here = || project.to_owned();
        let direct = |what: Option<Direct>| Act::Direct {
            project: here(),
            what: what.expect("one more"),
        };
        let after = |act: &Act| match act {
            Act::Say { .. } => Some(Act::OpenChat { agent: None }),
            Act::OpenChat { .. } => Some(Act::LoadOlder { agent: word() }),
            Act::LoadOlder { .. } => Some(Act::OpenItem { item: 1 }),
            Act::OpenItem { .. } => Some(Act::ClosePage { talking: true }),
            Act::ClosePage { .. } => Some(Act::Decide {
                project: here(),
                item: 1,
                decision: Decision::Deny { why: Some(word()) },
            }),
            Act::Decide { .. } => Some(Act::Pick {
                project: here(),
                item: 2,
                pick: Pick::Own { text: word() },
            }),
            Act::Pick { .. } => Some(Act::Agree {
                project: here(),
                item: 3,
            }),
            Act::Agree { .. } => Some(Act::TalkAbout {
                project: here(),
                item: 2,
                text: word(),
            }),
            Act::TalkAbout { .. } => Some(Act::Dismiss {
                project: here(),
                item: 2,
            }),
            Act::Dismiss { .. } => Some(Act::Subject { item: 2, on: true }),
            Act::Subject { .. } => Some(Act::OpenReport { task: 1 }),
            Act::OpenReport { .. } => Some(Act::OpenWorker { agent: word() }),
            Act::OpenWorker { .. } => Some(Act::OpenIdea {
                idea: 1,
                page: true,
            }),
            Act::OpenIdea { .. } => Some(Act::ShowChange { path: "a".into() }),
            Act::ShowChange { .. } => Some(Act::LookAgain),
            Act::LookAgain => Some(Act::ReadCite { cite: "S1".into() }),
            Act::ReadCite { .. } => Some(Act::ReadWhole {
                cite: Some("F1".into()),
            }),
            Act::ReadWhole { .. } => Some(Act::DropAbout),
            Act::DropAbout => Some(Act::OpenFile {
                agent: word(),
                path: word(),
                from: Some(1),
                to: None,
            }),
            Act::OpenFile { .. } => Some(Act::FileFrom { line: 1 }),
            Act::FileFrom { .. } => Some(Act::Next),
            Act::Next => Some(Act::OpenBoard {
                board: board::Board::Goals,
            }),
            Act::OpenBoard { .. } => Some(Act::Paste { agent: word() }),
            Act::Paste { .. } => Some(Act::PasteText {
                agent: word(),
                text: word(),
            }),
            Act::PasteText { .. } => Some(Act::DropPicture {
                agent: word(),
                at: 0,
            }),
            Act::DropPicture { .. } => Some(direct(every_direct(None))),
            Act::Direct { what, .. } if every_direct(Some(what)).is_some() => {
                Some(direct(every_direct(Some(what))))
            }
            Act::Direct { .. } => Some(Act::Stop {
                agent: working.clone(),
            }),
            Act::Stop { .. } => Some(Act::OpenLink {
                url: "https://example.com".into(),
            }),
            Act::OpenLink { .. } => Some(Act::Copy { text: word() }),
            Act::Copy { .. } => Some(Act::OpenHome),
            Act::OpenHome => Some(Act::OpenProject { id: word() }),
            Act::OpenProject { .. } => Some(Act::CloseWindow),
            Act::CloseWindow => Some(Act::LeaveAnyway {
                to: Way::Project { id: word() },
            }),
            Act::LeaveAnyway { .. } => Some(Act::OpenWithMessage {
                id: word(),
                text: word(),
            }),
            Act::OpenWithMessage { .. } => Some(Act::AddFolder { path: word() }),
            Act::AddFolder { .. } => Some(Act::CreateProject {
                name: word(),
                research: false,
                path: None,
            }),
            Act::CreateProject { .. } => None,
        };
        let first = Act::Say {
            agent: word(),
            text: word(),
        };
        std::iter::successors(Some(first), after).collect()
    }

    /// Messages cost money and change what the AI does. The user must see each one as their own
    /// message, so nothing but writing to an agent may send one: in the chat, or about a
    /// question ("Explain it" and "More ideas" are that too). Answering is direct. The
    /// exception is `OpenWithMessage`: the message that Home's agent wrote, after the user saw
    /// it and said yes. What may become of it is tested in `bridge.rs`.
    #[test]
    fn only_what_the_user_writes_is_sent_to_an_agent_as_a_message() {
        let snap = asking();
        let acts = every_act(&snap);
        let state = state_of(snap);
        for act in acts {
            let effects = done(act.clone(), &state, &mut Shown::default());
            let has = |is: fn(&Effect) -> bool| effects.iter().any(is);
            let message = has(|effect| {
                matches!(
                    effect,
                    Effect::Send(
                        Command::Conversation(ConversationCommand::Prompt { .. })
                            | Command::Inbox(InboxCommand::TalkAbout { .. })
                            | Command::Project(ProjectCommand::Open {
                                prompt: Some(_),
                                ..
                            })
                    )
                )
            });
            let first = has(|effect| matches!(effect, Effect::SendFirst(_)));
            let writes = matches!(act, Act::Say { .. } | Act::TalkAbout { .. });
            assert_eq!(message, writes, "{act:?}");
            let confirmed = matches!(act, Act::OpenWithMessage { .. });
            assert_eq!(first, confirmed, "{act:?}");
            // An answer is sent as an answer, or the checks above would have said nothing.
            if matches!(
                act,
                Act::Decide { .. }
                    | Act::Pick { .. }
                    | Act::Agree { .. }
                    | Act::Dismiss { .. }
                    | Act::Stop { .. }
                    | Act::Direct { .. }
            ) {
                assert!(!sent(&effects).is_empty(), "{act:?}");
            }
        }
    }

    /// A picture goes with one message, and is still there when that message was not taken.
    #[test]
    fn a_picture_goes_with_the_next_message_and_leaves_once_that_has_arrived() {
        let state = state_of(asking());
        let agent = AgentId(dovetail_core::COORDINATOR.into());
        let picture = Attachment {
            path: "/tmp/1.png".into(),
            media_type: ImageType::Png,
            size: 1,
        };
        let mut shown = Shown::default();
        shown.take_in(&Event::App(AppEvent::Pasted {
            agent: agent.clone(),
            paste: Paste::Image(picture.clone()),
        }));
        let say = || Act::Say {
            agent: agent.0.clone(),
            text: "look".into(),
        };
        let with = prompt(agent.clone(), "look".into(), vec![picture]);
        assert_eq!(
            sent(&done(say(), &state, &mut shown)),
            std::slice::from_ref(&with)
        );
        // Sent again, as nothing came of the first.
        assert_eq!(sent(&done(say(), &state, &mut shown)), [with]);

        let tails = &state.snap().conversations;
        let entries = tails[&agent].entries.iter();
        let mut mine = entries.clone().next().expect("an entry").clone();
        mine.kind = EntryKind::User;
        shown.take_in(&Event::Conversation(ConversationEvent::Appended {
            agent: agent.clone(),
            entry: mine,
        }));
        let without = prompt(agent.clone(), "look".into(), Vec::new());
        assert_eq!(sent(&done(say(), &state, &mut shown)), [without]);
    }

    /// The page says that a question is gone; closing it brings the idea's page back.
    #[test]
    fn a_question_that_is_gone_closes_at_once_beside_an_idea() {
        let mut snap = asking();
        let mut shown = Shown::default();
        let idea = snap.ideas[0].id;
        idea::open(idea, true, &snap, &mut shown);
        done(
            Act::OpenItem { item: 3 },
            &state_of(snap.clone()),
            &mut shown,
        );
        shown.chat = Some(dovetail_api::idea::idea_agent(idea));
        shown.idea_away = false;
        snap.inbox.clear();
        let state = state_of(snap);
        assert!(shown.round.is_some());
        assert!(idea::on_page(state.snap(), &shown).is_none());
        done(Act::ClosePage { talking: false }, &state, &mut shown);
        assert!(shown.round.is_none());
        assert!(idea::on_page(state.snap(), &shown).is_some());
    }

    #[test]
    fn a_round_is_sent_as_one_message_after_talking_and_with_an_added_option() {
        let mut snap = asking();
        let project = snap.project.as_ref().expect("a project").id.0.clone();
        let state = state_of(snap.clone());
        let mut shown = Shown::default();
        let pick = |item, number| Act::Pick {
            project: project.clone(),
            item,
            pick: Pick::Option { number },
        };
        // `n` puts the question on the page, in the chat where it can be talked about.
        shown.at = Some(InboxId(2));
        assert!(done(Act::Next, &state, &mut shown).is_empty());
        assert_eq!(shown.page, Some(InboxId(3)));
        assert_eq!(shown.chat, Some(snap.inbox[2].agent.clone()));

        assert!(done(pick(3, 1), &state, &mut shown).is_empty());
        assert_eq!(shown.page, Some(InboxId(4)));

        // Talking sends the words and nothing else: the question stays, and so does the pick.
        let talk = Act::TalkAbout {
            project: project.clone(),
            item: 4,
            text: " Both? ".into(),
        };
        let words = Command::Inbox(InboxCommand::TalkAbout {
            item: InboxId(4),
            text: "Both?".into(),
            attachments: Vec::new(),
        });
        assert_eq!(sent(&done(talk, &state, &mut shown)), [words]);
        assert_eq!(shown.page, Some(InboxId(4)));
        assert_eq!(shown.picks.len(), 1);

        // Closed and opened again, the pick is there, and `n` lands on what is left.
        done(Act::ClosePage { talking: false }, &state, &mut shown);
        shown.at = Some(InboxId(2));
        done(Act::Next, &state, &mut shown);
        assert_eq!(shown.page, Some(InboxId(4)));
        assert_eq!(shown.picks[&InboxId(3)], "A");

        let typed = "a\u{200d}b";
        let own = Act::Pick {
            project: project.clone(),
            item: 3,
            pick: Pick::Own { text: typed.into() },
        };
        let mut kept = shown.clone();
        done(Act::OpenItem { item: 3 }, &state, &mut kept);
        done(own, &state, &mut kept);
        let opened = kept.round.as_ref().expect("a round");
        let view = crate::view::round::round(state.snap(), &kept, opened);
        assert_eq!(view.questions[0].picked.as_deref(), Some(typed));

        snap.inbox[3].options.push(QuestionOption {
            label: "Both".into(),
            why: "from the chat".into(),
            mark: Some(OptionMark::Yours),
        });
        let state = state_of(snap);
        let effects = done(pick(4, 3), &state, &mut shown);
        let answer = |item, text: &str| QuestionAnswer {
            item: InboxId(item),
            text: text.into(),
        };
        let one = Command::Inbox(InboxCommand::AnswerRound {
            answers: vec![answer(3, "A"), answer(4, "Both")],
        });
        assert_eq!(sent(&effects), [one]);
    }

    /// A question that was taken back, or answered in the terminal app, gets no answer and no
    /// words from here, and the page says so.
    #[test]
    fn a_question_that_is_gone_gets_no_answer() {
        let mut snap = asking();
        let project = snap.project.as_ref().expect("a project").id.0.clone();
        let mut shown = Shown::default();
        let pick = |item| Act::Pick {
            project: project.clone(),
            item,
            pick: Pick::Option { number: 2 },
        };
        let state = state_of(snap.clone());
        done(Act::OpenItem { item: 3 }, &state, &mut shown);
        done(pick(3), &state, &mut shown);

        // Dismissing takes the one shown and no other, and is nothing to report.
        let mut kept = shown.clone();
        let dismiss = Act::Dismiss {
            project: project.clone(),
            item: 4,
        };
        let one = Command::Inbox(InboxCommand::Dismiss { item: InboxId(4) });
        assert_eq!(sent(&done(dismiss, &state, &mut kept)), [one]);
        assert_eq!(kept.page, Some(InboxId(3)));
        assert_eq!(kept.picks[&InboxId(3)], "B");
        assert_eq!(kept.round.expect("a round").items, [InboxId(3)]);

        snap.inbox.retain(|i| i.id != InboxId(4));
        let state = state_of(snap.clone());

        let talk = Act::TalkAbout {
            project: project.clone(),
            item: 4,
            text: "x".into(),
        };
        for act in [pick(4), talk] {
            let effects = done(act, &state, &mut shown);
            assert!(matches!(effects[..], [Effect::Tell(Answer::Failed { .. })]));
        }
        let elsewhere = Act::Pick {
            project: "elsewhere".into(),
            item: 3,
            pick: Pick::Option { number: 1 },
        };
        assert!(sent(&done(elsewhere, &state, &mut shown)).is_empty());

        let shows =
            |state: &State, shown: &Shown| match page::page(state, shown, &HostView::Connecting) {
                page::Page::Round(round) => *round,
                other => panic!("{other:?}"),
            };
        let round = shows(&state, &shown);
        assert!(round.gone.is_some());
        assert_eq!(round.item, Some(3));
        assert_eq!(round.send.as_deref(), Some("Send the answer"));
        let agree = Act::Agree {
            project: project.clone(),
            item: 3,
        };
        let left = Command::Inbox(InboxCommand::AnswerRound {
            answers: vec![QuestionAnswer {
                item: InboxId(3),
                text: "B".into(),
            }],
        });
        assert_eq!(sent(&done(agree, &state, &mut shown.clone())), [left]);

        snap.inbox.clear();
        let round = shows(&state_of(snap), &shown);
        assert!(round.gone.is_some() && round.questions.is_empty());
        assert_eq!(round.item, None);
    }

    /// An answer lands on the request the user read, or on nothing: not on the next one, not on
    /// one of another project with the same number, and not twice.
    #[test]
    fn an_answer_goes_to_its_request_and_a_gone_one_gets_none() {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let mut snap = mock.state().clone();
        let project = snap.project.as_ref().expect("a project").id.0.clone();
        let agent = snap.agents[0].id.clone();
        let item = |id| dovetail_api::inbox::InboxItem {
            id: InboxId(id),
            agent: agent.clone(),
            at_ms: 0,
            title: None,
            options: Vec::new(),
            round: None,
            kind: InboxKind::Permission {
                tool: "Bash".into(),
                input: serde_json::json!({"command": "ls"}),
                reason: None,
                suggestions: Vec::new(),
            },
        };
        snap.inbox = vec![item(4), item(5)];
        let mut shown = Shown::default();
        let answer = |snap: &Snapshot, shown: &mut Shown, project: &str, id, decision| {
            decide(project, InboxId(id), decision, snap, shown)
        };
        let command = |id, answer| {
            Command::Inbox(InboxCommand::AnswerPermission {
                item: InboxId(id),
                answer,
            })
        };

        let effects = answer(&snap, &mut shown, &project, 4, Decision::Allow);
        assert_eq!(sent(&effects), [command(4, PermissionAnswer::Allow)]);
        // The next one of the same agent is on the page now.
        assert_eq!(shown.page, Some(InboxId(5)));

        // No rule was offered, so "always" is no answer at all.
        let effects = answer(&snap, &mut shown, &project, 5, Decision::Always);
        assert!(sent(&effects).is_empty());
        let effects = answer(&snap, &mut shown, "elsewhere", 5, Decision::Allow);
        assert!(sent(&effects).is_empty());

        snap.inbox.clear();
        let effects = answer(&snap, &mut shown, &project, 5, Decision::Allow);
        assert!(sent(&effects).is_empty());
        assert!(matches!(effects[..], [Effect::Tell(Answer::Failed { .. })]));
    }
}
