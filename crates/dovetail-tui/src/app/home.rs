//! The Home greeter's app side: showing it, which column has the keys, typing in its chat, and
//! the `y`/`n` questions the Home agent's tools raise (`home_open_project` with a prompt,
//! `home_create_project`). The screen itself is `buffers::home`.

use dovetail_api::{
    Command,
    tracking::project::{ProjectCommand, ProjectId, ProjectKind},
};
use std::path::PathBuf;

use crate::buffers::home::{self, HomeSide};
use crate::keymap::mode::Mode;
use crate::layout::region::{BufferKind, RegionId};

use super::{App, ChatSite, Confirm, Then};

impl App {
    /// Shows the greeter in the main region, without stopping anything: the open project's
    /// sessions go on. `typing` opens the composer at once (launch, and when there is no project
    /// to go back to); otherwise Normal mode, so one `Esc` returns to the project.
    pub(super) fn show_home(&mut self, typing: bool) {
        self.park_chat();
        self.regions.show(RegionId::Main, BufferKind::Home);
        self.regions.set_focus(RegionId::Main);
        self.buffers.home.set_side(HomeSide::Left);
        if typing {
            self.home_type();
        }
    }

    /// Types in the Home chat: the left column gets the keys and its chat bar opens.
    pub(super) fn home_type(&mut self) {
        if self.chat_site != ChatSite::Home {
            self.chat_view_mut().park_chat();
        }
        self.chat_site = ChatSite::Home;
        self.buffers.home.set_side(HomeSide::Left);
        self.buffers
            .home
            .conversation_mut()
            .begin_chat(home::home_agent());
        self.input = None;
        self.regions.set_focus(RegionId::Main);
        self.mode = Mode::Insert;
        self.note = None;
    }

    /// `Tab`, `Ctrl-h`, `Ctrl-l` on Home: gives the keys to a column. Going left types at once
    /// while the chat is empty (the centred composer); going right closes the chat bar, keeping
    /// its draft.
    pub(super) fn home_switch(&mut self, to: Option<HomeSide>) {
        let to = to.unwrap_or(match self.buffers.home.side() {
            HomeSide::Left => HomeSide::Right,
            HomeSide::Right => HomeSide::Left,
        });
        // Already there: the key goes on to the layout, so the side panel and inbox stay reachable.
        if to == self.buffers.home.side() {
            match to {
                HomeSide::Left => self.regions.focus_left(),
                HomeSide::Right => self.regions.focus_right(),
            }
            return;
        }
        match to {
            HomeSide::Left if home::chat_is_empty(&self.snap) => self.home_type(),
            HomeSide::Left => {
                self.park_chat();
                self.buffers.home.set_side(HomeSide::Left);
            }
            HomeSide::Right => {
                self.park_chat();
                self.buffers.home.set_side(HomeSide::Right);
            }
        }
    }

    /// Whether the Home chat's bar is the one open (so Home keeps it open after a send).
    pub(super) fn home_chat_site(&self) -> bool {
        self.chat_site == ChatSite::Home
    }

    /// Home goes when something else takes the main region, however it got there: its chat bar
    /// closes (the draft is kept) and the Home agent's questions are dropped, so none is asked,
    /// or answered, over a project.
    pub(super) fn settle_home(&mut self) {
        if self.regions.buffer(RegionId::Main) == BufferKind::Home {
            return;
        }
        if self.chat_site == ChatSite::Home {
            self.park_chat();
        }
        self.drop_waiting_confirms();
        self.confirm.take_if(|c| c.from_home);
    }

    /// Forgets the Home agent's questions that have not been asked yet.
    pub(super) fn drop_waiting_confirms(&mut self) {
        self.waiting_confirms.clear();
    }

    /// Asks the oldest waiting question once nothing else is asked and the user is in Normal
    /// mode. While they type, the question waits ([`App::waiting_notice`]), so no keystroke is
    /// taken for its answer.
    pub(super) fn promote_confirm(&mut self) {
        if self.confirm.is_none() && self.mode == Mode::Normal && self.input.is_none() {
            self.confirm = self.waiting_confirms.pop_front();
        }
    }

    /// What the status bar says while a question waits for the user to leave Insert mode.
    pub(super) fn waiting_notice(&self) -> Option<String> {
        let n = self.waiting_confirms.len();
        (n > 0 && self.confirm.is_none()).then(|| {
            format!(
                "{n} question{} from Home: press Esc to answer",
                if n == 1 { "" } else { "s" }
            )
        })
    }

    /// The Home agent asked to open a project with a first message: asks before switching.
    /// `y` has the core open it and forward the message to its coordinator.
    pub(super) fn confirm_open_with_prompt(&mut self, id: ProjectId, name: &str, prompt: String) {
        let shown = crate::fmt::truncate(&prompt.replace('\n', " "), 120);
        self.waiting_confirms.push_back(
            Confirm::new(
                format!(
                    "Open {name} and send “{shown}”? This project's sessions stop and resume when \
                 you come back."
                ),
                Then::Commands(vec![Command::Project(ProjectCommand::Open {
                    id,
                    prompt: Some(prompt),
                })]),
            )
            .by_home(),
        );
    }

    /// The Home agent asked to create a project: always asks first.
    pub(super) fn confirm_create_project(
        &mut self,
        name: String,
        kind: ProjectKind,
        path: Option<PathBuf>,
    ) {
        let (what, create) = match kind {
            ProjectKind::Code => (
                "code",
                ProjectCommand::Create {
                    name: name.clone(),
                    account: None,
                    working_dir: None,
                    repo: path.clone(),
                },
            ),
            ProjectKind::Research => (
                "research",
                ProjectCommand::Create {
                    name: name.clone(),
                    account: None,
                    working_dir: path.clone(),
                    repo: None,
                },
            ),
        };
        let at = path.map_or_else(String::new, |p| format!(" at {}", p.display()));
        self.waiting_confirms.push_back(
            Confirm::new(
                format!("Create {what} project {name}{at}?"),
                Then::Commands(vec![Command::Project(create)]),
            )
            .by_home(),
        );
    }
}
