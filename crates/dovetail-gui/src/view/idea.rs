//! Ideas (ADR 0040): their rows in the sidebar, and the page beside an idea's chat. The page
//! belongs to that chat: it is there while the chat is open and nothing else is on the page.

use dovetail_api::Snapshot;
use dovetail_api::agent::{Agent, AgentId, AgentKind};
use dovetail_api::idea::{IDEA_PAGE_MAX, Idea, IdeaId, idea_agent};
use dovetail_api::inbox::InboxId;
use serde::Serialize;

use super::board::Offer;
use super::side::{self, WorkerState};
use super::{Shown, board, home, page};
use crate::act::{Act, Effect};
use crate::direct::Direct;
use crate::format::{self, visible};
use crate::view::Answer;

/// An idea in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct IdeaRow {
    /// Its id, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// What it is about.
    pub title: String,
    /// Whether its chat works.
    pub state: WorkerState,
    /// What the chat does right now, in a few words.
    pub now: String,
    /// Whether the page is sent.
    pub note: String,
}

/// The page of an idea.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct IdeaPage {
    /// Its id, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Whose chat it is, for `Act`.
    pub agent: String,
    /// What it is about.
    pub title: String,
    /// Whether it is sent, in words.
    pub state: String,
    /// The page, as HTML; empty until the chat has written it.
    pub page: String,
    /// It is longer than what is shown.
    pub cut: bool,
    /// The file it is in.
    pub file: String,
    /// What can be done with it.
    pub offers: Vec<Offer>,
    /// The first of them is the main one: there is something to send.
    pub main: bool,
}

/// What an open chat says about its idea.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AboutIdea {
    /// The idea, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// What it is about.
    pub title: String,
    /// The user closed its page.
    pub away: bool,
}

/// An idea on its way: it opens when it is there.
#[derive(Debug, Clone, Copy)]
pub struct Starting {
    /// The newest idea there was.
    after: Option<IdeaId>,
    /// Its page opens too.
    page: bool,
}

impl Starting {
    /// Remembers that the user starts one now.
    pub fn new(snap: &Snapshot, page: bool) -> Starting {
        Starting {
            after: snap.ideas.iter().map(|i| i.id).max(),
            page,
        }
    }

    /// Whether `idea` is the one.
    pub fn is(&self, idea: IdeaId) -> bool {
        self.after.is_none_or(|after| idea > after)
    }
}

/// The idea that `agent` is the chat of.
pub fn of<'a>(snap: &'a Snapshot, agent: &AgentId) -> Option<&'a Idea> {
    let agents = &snap.agents;
    if !agents.iter().any(|a| is_chat(a) && a.id == *agent) {
        return None;
    }
    snap.ideas.iter().find(|i| idea_agent(i.id) == *agent)
}

fn is_chat(agent: &Agent) -> bool {
    agent.kind == AgentKind::Ideate
}

/// The open ideas, the newest first.
pub fn rows(snap: &Snapshot) -> Vec<IdeaRow> {
    let row = |idea: &Idea| {
        let id = idea_agent(idea.id);
        let chat = snap.agents.iter().find(|a| a.id == id);
        let at_work = chat.and_then(side::at_work);
        let (state, now) = at_work.unwrap_or((WorkerState::Idle, String::new()));
        IdeaRow {
            id: idea.id.0,
            title: visible(&idea.title),
            now: match state {
                WorkerState::Idle => String::new(),
                _ => now,
            },
            state,
            note: stands(idea).into(),
        }
    };
    snap.ideas.iter().rev().map(row).collect()
}

fn stands(idea: &Idea) -> &'static str {
    match (idea.sent_ms, idea.changed) {
        (Some(_), true) => "Changed since you sent it",
        (Some(_), false) => "Sent to the coordinator",
        (None, _) if idea.page.trim().is_empty() => "Nothing is written down yet",
        (None, _) => "Not sent yet",
    }
}

/// The idea whose page is on the screen: its chat is open, and nothing else is on the page.
pub fn on_page<'a>(snap: &'a Snapshot, shown: &Shown) -> Option<&'a Idea> {
    let other = shown.file.is_some()
        || shown.report.as_ref().is_some_and(|r| !r.away)
        || shown.worker.is_some()
        || shown.board.is_some()
        || shown.page.is_some_and(|id| asked(snap, shown, id));
    let chat = shown.chat.as_ref().filter(|_| !other && !shown.idea_away)?;
    of(snap, chat)
}

/// Whether the request or question `id` is still something to show.
fn asked(snap: &Snapshot, shown: &Shown, id: InboxId) -> bool {
    page::permission(snap, id).is_some()
        // Also one that is answered or taken back: the page says so until it is closed.
        || shown.round.is_some()
}

/// The page of `idea`.
pub fn view(snap: &Snapshot, idea: &Idea) -> IdeaPage {
    let id = idea.id.0;
    let offer = |title: &str, what| Offer {
        group: "This idea".into(),
        title: title.into(),
        note: None,
        on: false,
        act: Act::Direct {
            project: board::project(snap),
            what,
        },
    };
    let written = !idea.page.trim().is_empty();
    let main = written && (idea.sent_ms.is_none() || idea.changed);
    let mut offers = Vec::new();
    if main {
        let send = match idea.sent_ms {
            Some(_) => "Send it again",
            None => "Send to coordinator",
        };
        offers.push(offer(send, Direct::SendIdea { idea: id }));
    }
    let close = Direct::CloseIdea {
        idea: id,
        sure: false,
    };
    offers.push(offer("Close this idea", close));
    IdeaPage {
        id,
        agent: idea_agent(idea.id).0,
        title: visible(&idea.title),
        state: stands(idea).into(),
        page: format::markdown(&idea.page),
        cut: idea.page.chars().count() >= IDEA_PAGE_MAX,
        file: home::short(&idea.file.display().to_string()),
        offers,
        main,
    }
}

/// What the chat `agent` says about its idea.
pub fn about(snap: &Snapshot, shown: &Shown, agent: &AgentId) -> Option<AboutIdea> {
    let idea = of(snap, agent)?;
    Some(AboutIdea {
        id: idea.id.0,
        title: visible(&idea.title),
        away: shown.idea_away,
    })
}

/// Opens an idea: its chat in the middle, and its page beside it when `page` says so.
pub fn open(id: IdeaId, page: bool, snap: &Snapshot, shown: &mut Shown) -> Vec<Effect> {
    if !snap.ideas.iter().any(|i| i.id == id) {
        return vec![Effect::Tell(Answer::Failed {
            message: "That idea is closed.".into(),
        })];
    }
    show(id, page, shown);
    // The user may have changed the file.
    let look = dovetail_api::idea::IdeaCommand::Look { idea: id };
    vec![Effect::Send(dovetail_api::Command::Idea(look))]
}

pub(super) fn show(id: IdeaId, page: bool, shown: &mut Shown) {
    (shown.page, shown.round, shown.aside) = (None, None, None);
    (shown.report, shown.worker, shown.file) = (None, None, None);
    shown.board = None;
    shown.chat = Some(idea_agent(id));
    shown.idea_away = !page;
}

impl Shown {
    /// The idea the user started is there, or it could not be started.
    pub(super) fn idea_came(&mut self, id: Option<IdeaId>) {
        match (self.starting, id) {
            (Some(starting), Some(id)) if starting.is(id) => {
                self.starting = None;
                show(id, starting.page, self);
            }
            (_, None) => self.starting = None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::HostView;
    use crate::state::State;
    use crate::view::page::{Page, page};
    use dovetail_api::ServerMsg;

    fn world() -> State {
        let mock = dovetail_mock::MockCore::new(dovetail_mock::MockConfig::default());
        let mut state = State::default();
        state.receive(ServerMsg::Snapshot(mock.state().clone()));
        state
    }

    fn on(state: &State, shown: &Shown) -> Page {
        page(state, shown, &HostView::Connecting)
    }

    #[test]
    fn an_idea_opens_with_its_page_which_goes_and_comes_with_its_chat() {
        let state = world();
        let snap = state.snap();
        let idea = snap.ideas[0].id;
        let mut shown = Shown::default();
        open(idea, true, snap, &mut shown);
        assert!(
            matches!(on(&state, &shown), Page::Idea(p) if p.id == idea.0 && !p.page.is_empty())
        );

        // The coordinator's chat has none.
        let act = |act, shown: &mut Shown| {
            crate::act::perform(act, &state, &HostView::Connecting, shown);
        };
        act(Act::ClosePage { talking: false }, &mut shown);
        assert!(matches!(on(&state, &shown), Page::Closed { .. }));
        assert!(about(snap, &shown, &idea_agent(idea)).unwrap().away);
        open(idea, true, snap, &mut shown);
        act(Act::OpenChat { agent: None }, &mut shown);
        assert!(matches!(on(&state, &shown), Page::Closed { .. }));
    }

    #[test]
    fn its_row_says_what_the_chat_does() {
        let mut snap = world().snap().clone();
        assert_eq!(rows(&snap)[0].state, WorkerState::Idle);
        let agent = idea_agent(snap.ideas[0].id);
        for chat in snap.agents.iter_mut().filter(|a| a.id == agent) {
            chat.status = dovetail_api::agent::AgentStatus::Working;
        }
        let row = &rows(&snap)[0];
        assert_eq!(
            (row.state, row.now.as_str()),
            (WorkerState::Run, "Thinking")
        );
    }

    #[test]
    fn it_can_be_sent_once_there_is_a_page_and_again_when_it_changed() {
        let state = world();
        let snap = state.snap();
        let mut idea = snap.ideas[0].clone();
        let first = |idea: &Idea| view(snap, idea).offers[0].title.clone();
        (idea.sent_ms, idea.changed) = (None, false);
        assert_eq!(first(&idea), "Send to coordinator");
        idea.sent_ms = Some(1);
        assert_eq!(first(&idea), "Close this idea");
        assert_eq!(stands(&idea), "Sent to the coordinator");
        idea.changed = true;
        assert_eq!(first(&idea), "Send it again");
        idea.page = " \n".into();
        assert!(!view(snap, &idea).main);
    }

    #[test]
    fn only_a_new_idea_opens_by_itself() {
        let state = world();
        let snap = state.snap();
        let old = snap.ideas[0].id;
        let mut shown = Shown {
            starting: Some(Starting::new(snap, true)),
            ..Shown::default()
        };
        shown.idea_came(Some(old));
        assert_eq!(shown.chat, None);
        shown.idea_came(Some(IdeaId(old.0 + 5)));
        assert_eq!(shown.chat, Some(idea_agent(IdeaId(old.0 + 5))));
        assert!(shown.starting.is_none());
    }
}
