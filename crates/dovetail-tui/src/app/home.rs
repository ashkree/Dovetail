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

    /// Home's chat bar goes when something else takes the main region: its draft is kept.
    pub(super) fn settle_home(&mut self) {
        if self.chat_site == ChatSite::Home
            && self.regions.buffer(RegionId::Main) != BufferKind::Home
        {
            self.park_chat();
        }
    }

    /// The Home agent asked to open a project with a first message: asks before switching.
    /// `y` has the core open it and forward the message to its coordinator.
    pub(super) fn confirm_open_with_prompt(&mut self, id: ProjectId, name: &str, prompt: String) {
        let shown = crate::fmt::truncate(&prompt.replace('\n', " "), 120);
        self.confirm = Some(Confirm {
            prompt: format!(
                "Open {name} and send “{shown}”? This project's sessions stop and resume when \
                 you come back."
            ),
            then: Then::Commands(vec![Command::Project(ProjectCommand::Open {
                id,
                prompt: Some(prompt),
            })]),
            otherwise: None,
        });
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
        self.confirm = Some(Confirm {
            prompt: format!("Create {what} project {name}{at}?"),
            then: Then::Commands(vec![Command::Project(create)]),
            otherwise: None,
        });
    }
}
