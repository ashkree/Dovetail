//! Ideas (ADR 0040): a chat that sees the project's notes and not its code, and writes one page.
//! It starts in Dovetail's data folder, where Claude Code finds none of a repo's `CLAUDE.md`
//! files, and gets the notes by permission rules ([`rules`]; `docs/spikes/ideate-folder.md`).
//! Only the user sends a page on, and only to the coordinator.

mod db;
mod rules;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use dovetail_api::Event;
use dovetail_api::activity::ActivityKind;
use dovetail_api::agents::agent::{AgentId, AgentKind, PermissionMode};
use dovetail_api::agents::conversation::{Attachment, EntryKind};
use dovetail_api::agents::idea::{
    IDEA_PAGE_MAX, Idea, IdeaCommand, IdeaEvent, IdeaId, agent_idea, idea_agent,
};

use crate::engine::{Core, new_agent};
use crate::paths::Paths;
use crate::projects::Project;
use crate::storage::{AgentRow, DbError, now_ms};

pub(crate) use rules::Rules;

/// Longest title, in characters.
const TITLE_MAX: usize = 60;

/// The open project's ideas.
#[derive(Default)]
pub(crate) struct Ideas {
    all: BTreeMap<IdeaId, Kept>,
    /// The coordinator was asked for the page on the product since the start.
    asked_product: bool,
    /// Sessions whose rules are out of date: each ends after its turn, and starts again with new
    /// ones when the user writes.
    stale: BTreeSet<AgentId>,
    /// What the user wrote to a session while it ended.
    held: Vec<(AgentId, Held)>,
}

/// A message that waits for its session to end: what is sent, what is shown, the attachments.
type Held = (String, String, Vec<Attachment>);

/// An idea, and what its page said when it was sent.
#[derive(Debug, Clone)]
pub(crate) struct Kept {
    idea: Idea,
    /// The user's words that started it.
    words: String,
    sent: Option<String>,
}

/// Why something about an idea cannot be done.
#[derive(Debug, thiserror::Error)]
enum IdeaError {
    #[error("this folder is no project yet, so it has no place for ideas")]
    NoProject,
    #[error("say what the idea is about")]
    NoWords,
    #[error("that idea is closed")]
    Closed,
    #[error("its page is not written yet: ask the chat to write down what you have so far")]
    NoPage,
    #[error("{path} could not be read: {1}", path = .0.display())]
    Read(PathBuf, std::io::Error),
    #[error("{path} could not be made: {1}", path = .0.display())]
    Folder(PathBuf, std::io::Error),
    #[error(transparent)]
    Db(#[from] DbError),
}

impl Ideas {
    pub(crate) fn all(&self) -> impl Iterator<Item = &Idea> {
        self.all.values().map(|k| &k.idea)
    }
}

impl Core {
    pub(crate) async fn handle_idea_command(&mut self, command: IdeaCommand) {
        let done = match command {
            IdeaCommand::Start { text } => self.start_idea(&text).await,
            IdeaCommand::Look { idea } => {
                self.look_at_idea(idea);
                Ok(())
            }
            IdeaCommand::Send { idea } => self.send_idea(idea).await,
            IdeaCommand::Close { idea } => {
                // A chat that is gone already leaves only the idea.
                if self.agents.rows.contains_key(&idea_agent(idea)) {
                    self.close_slice(&idea_agent(idea), false);
                } else {
                    self.idea_closed(&idea_agent(idea));
                }
                Ok(())
            }
        };
        if let Err(e) = done {
            self.fail(e);
        }
    }

    pub(crate) async fn load_ideas(&mut self) -> Result<(), DbError> {
        for mut kept in self.db.load_ideas().await? {
            kept.idea.file = self.idea_file(&kept.idea.file);
            read_page(&mut kept);
            self.agents.ideas.all.insert(kept.idea.id, kept);
        }
        Ok(())
    }

    /// The folder of the project's notes that Dovetail keeps: `.dovetail` in the project's folder,
    /// or its own.
    fn notes_folder(&self) -> Option<PathBuf> {
        let project = self.tracking.project.registered()?;
        Some(notes_of(&self.paths, project))
    }

    /// The ideas' pages and the page on the product: files a chat may name.
    pub(crate) fn idea_files(&self) -> Vec<PathBuf> {
        let ideas = self.agents.ideas.all().map(|i| i.file.clone());
        let notes = self.notes_folder().map(|n| n.join("ideas"));
        ideas.chain(notes).chain(self.product_page()).collect()
    }

    /// The project's folder or its repos changed: the pages may be elsewhere, and what a running
    /// session may read is out of date.
    pub(crate) fn idea_places_changed(&mut self) {
        let ids: Vec<IdeaId> = self.agents.ideas.all.keys().copied().collect();
        for id in ids {
            let file = self.agents.ideas.all.get(&id).map(|k| k.idea.file.clone());
            let Some(file) = file.map(|f| self.idea_file(&f)) else {
                continue;
            };
            if let Some(kept) = self.agents.ideas.all.get_mut(&id)
                && kept.idea.file != file
            {
                kept.idea.file = file;
                read_page(kept);
                self.idea_changed(id);
            }
            let agent = idea_agent(id);
            if self.sessions.live.contains_key(&agent) {
                self.agents.ideas.stale.insert(agent.clone());
                self.end_stale_idea(&agent);
            }
        }
    }

    /// Ends `agent`'s session if its rules are out of date and no turn runs.
    pub(crate) fn end_stale_idea(&mut self, agent: &AgentId) {
        if self.agents.ideas.stale.contains(agent)
            && let Some(live) = self.sessions.live.get_mut(agent)
            && !live.turn.busy()
            && !live.stopping
        {
            live.stopping = true;
            live.session.shutdown(crate::engine::shutdown::QUIT_GRACE);
        }
    }

    /// Keeps what the user wrote while the session of an idea ends; hands it back when none does.
    pub(crate) fn hold_for_idea(&mut self, agent: &AgentId, held: Held) -> Result<(), Held> {
        let ending = self.sessions.live.get(agent).is_some_and(|l| l.stopping);
        if !ending || !self.agents.ideas.stale.contains(agent) {
            return Err(held);
        }
        self.agents.ideas.held.push((agent.clone(), held));
        Ok(())
    }

    /// A session ended: what waited for that goes to the next one.
    pub(crate) fn idea_session_ended(&mut self, agent: &AgentId) {
        if !self.agents.ideas.stale.remove(agent) {
            return;
        }
        let held = std::mem::take(&mut self.agents.ideas.held);
        let (mine, others): (Vec<_>, Vec<_>) = held.into_iter().partition(|(a, _)| a == agent);
        self.agents.ideas.held = others;
        for (_, (sent, shown, attachments)) in mine {
            if let Err(e) = self.say(agent, sent, shown, attachments) {
                self.fail(e);
            }
        }
    }

    /// Where an idea's page is now: a project that was moved or renamed took its pages along.
    fn idea_file(&self, stored: &Path) -> PathBuf {
        match (self.notes_folder(), stored.file_name()) {
            (Some(notes), Some(name)) if !stored.exists() => notes.join("ideas").join(name),
            _ => stored.to_owned(),
        }
    }

    /// The page on what the product does today, which the coordinator keeps.
    fn product_page(&self) -> Option<PathBuf> {
        // Without code there is nothing an idea would miss.
        if self.tracking.project.is_research() {
            return None;
        }
        Some(self.notes_folder()?.join("product.md"))
    }

    async fn start_idea(&mut self, text: &str) -> Result<(), IdeaError> {
        let text = text.trim();
        let first = text.lines().next().unwrap_or_default();
        if first.is_empty() {
            return Err(IdeaError::NoWords);
        }
        let project = self.tracking.project.registered().cloned();
        let project = project.ok_or(IdeaError::NoProject)?;
        let ideas = self
            .notes_folder()
            .ok_or(IdeaError::NoProject)?
            .join("ideas");
        for folder in [&ideas, &self.paths.ideate_dir(&project.id)] {
            std::fs::create_dir_all(folder).map_err(|e| IdeaError::Folder(folder.to_owned(), e))?;
        }
        crate::research::ensure_exclude_for_root(&project, &ideas);

        let mut title: String = first.chars().take(TITLE_MAX).collect();
        if title.len() < first.len() {
            title.push('…');
        }
        let name = self.idea_name(&ideas, first);
        let idea = Idea {
            id: IdeaId(0),
            title,
            file: ideas.join(format!("{name}.md")),
            page: String::new(),
            sent_ms: None,
            changed: false,
        };
        let id = self.db.insert_idea(idea.clone(), text.to_owned()).await?;
        let agent = idea_agent(id);
        let mut new = new_agent(agent.clone(), name.clone(), AgentKind::Ideate, None);
        // It runs in `dontAsk`, where nothing outside its rules runs.
        new.permission_mode = PermissionMode::Manual;
        let row = AgentRow {
            agent: new,
            session_id: Some(uuid::Uuid::new_v4().to_string()),
            transcript_path: None,
            task_list_id: Some(self.task_list_id(None, &agent.0)),
            created_ms: now_ms(),
            tool_use_id: None,
            claude_home: None,
            takeover: None,
            model_choice: None,
            repo: None,
        };
        let kept = Kept {
            idea: Idea { id, ..idea },
            words: text.to_owned(),
            sent: None,
        };
        // The agent first: a client that opens the idea finds its chat.
        self.agents.rows.insert(agent.clone(), row);
        self.save_agent(&agent);
        self.agents.ideas.all.insert(id, kept);
        self.idea_changed(id);
        self.activity(
            ActivityKind::Lifecycle,
            Some(&agent),
            format!("idea {name} started"),
        );
        self.ask_product_page();
        if let Err(e) = self.send_text(&agent, text, EntryKind::User, text.to_owned()) {
            // The words stay in the chat, and the session that starts later is told them.
            self.add_entry(&agent, EntryKind::User, text.to_owned());
            self.fail(e);
        }
        Ok(())
    }

    /// A name for the file and the session, from the first words.
    fn idea_name(&self, ideas: &Path, words: &str) -> String {
        let slug = crate::projects::slug(words);
        let slug: Vec<&str> = slug.split('-').filter(|w| !w.is_empty()).take(6).collect();
        let slug = match slug.join("-") {
            short if short.is_empty() => "idea".to_owned(),
            short => short.chars().take(48).collect(),
        };
        let taken = |name: &str| {
            let mut agents = self.agents.rows.values();
            let file = ideas.join(format!("{name}.md"));
            // One whose page is not written yet has no file.
            let mut others = self.agents.ideas.all();
            file.exists() || agents.any(|r| r.agent.name == name) || others.any(|i| i.file == file)
        };
        let mut name = slug.clone();
        let mut n = 2;
        while taken(&name) {
            name = format!("{slug}-{n}");
            n += 1;
        }
        name
    }

    /// The first idea of a project needs to know what there is.
    fn ask_product_page(&mut self) {
        let Some(page) = self.product_page().filter(|p| !p.exists()) else {
            return;
        };
        if std::mem::replace(&mut self.agents.ideas.asked_product, true) {
            return;
        }
        self.tell_coordinator(format!(
            "the user started an idea. Its chat does not see the code, so it needs a page on what \
             the product does today, and there is none. Write `{}`: at most one page, in the \
             user's words. Say what it is for, who uses it, what they can do with it and how that \
             works for them, and what it does not do. No files, no code, no plans. Then go on \
             with what you were doing. The idea itself is not for you before they send it.",
            page.display()
        ));
    }

    /// For the coordinator's role prompt: which of the notes are its own to keep, and which are not
    /// to be read yet.
    pub(crate) fn about_ideas(&self) -> Option<String> {
        let ideas = self.notes_folder()?.join("ideas");
        let product = self.product_page().map_or_else(String::new, |page| {
            format!(
                "\n- `{}` says what the product does today, for chats that do not see the code. \
                 Once it exists, keep it true: when work lands that changes what the user can do, \
                 change it there, in their words, without files or code.",
                page.display()
            )
        });
        Some(format!(
            "# Ideas\n\n- The user works ideas out in chats of their own, each with a page in \
             `{}`. Do not read or mention a page before they send it to you: a half-formed idea is \
             not work.{product}",
            ideas.display()
        ))
    }

    /// For a note that work has landed.
    pub(crate) fn product_reminder(&self) -> String {
        match self.product_page().filter(|p| p.exists()) {
            Some(page) => format!(
                " If it changed what the user can do, bring `{}` up to date.",
                page.display()
            ),
            None => String::new(),
        }
    }

    /// What an idea's session may read and write; also what the coordinator may write there.
    pub(crate) fn notes_rules(&self, agent: &AgentId) -> Rules {
        let Some(notes) = self.notes_folder() else {
            return Rules::default();
        };
        let kind = self.agents.rows.get(agent).map(|r| r.agent.kind);
        if kind == Some(AgentKind::Coordinator) {
            return self
                .product_page()
                .map_or_else(Rules::default, |p| rules::keeps_product(&p));
        }
        let Some(idea) = agent_idea(agent)
            .filter(|_| kind == Some(AgentKind::Ideate))
            .and_then(|id| self.agents.ideas.all.get(&id))
        else {
            return Rules::default();
        };
        let project = &self.tracking.project;
        let folder = project.coordinator_folder(&self.paths);
        // Without a folder of its own, a project's notes are among Dovetail's own files.
        let mut open = match notes.starts_with(&folder) {
            true => vec![notes.clone()],
            false => vec![notes.join("ideas"), notes.join("product.md")],
        };
        open.extend(idea.idea.file.parent().map(Path::to_owned));
        // A recipe that cannot be read is reported where research is.
        open.extend(self.research_root().ok());
        // A project without repos has its folder in place of one.
        let code = project.repos().into_iter().filter(|r| !r.is_folder());
        let code: Vec<PathBuf> = code.map(|r| r.path).collect();
        rules::ideate(&rules::Notes {
            pages: idea.idea.file.parent().unwrap_or(&notes),
            open: &open,
            folder: &folder,
            code: &code,
            start: &self.session_cwd_of_ideas(),
        })
    }

    /// Where every idea's session starts.
    fn session_cwd_of_ideas(&self) -> PathBuf {
        self.paths.ideate_dir(self.tracking.project.key())
    }

    /// Added to an idea's prompt: which page is its own, and where the notes are.
    pub(crate) fn about_idea(&self, agent: &AgentId) -> Option<String> {
        let kept = self.agents.ideas.all.get(&agent_idea(agent)?)?;
        let folder = self.tracking.project.coordinator_folder(&self.paths);
        let product = match self.product_page() {
            Some(page) => format!(
                "- What the product does today: `{}`. Read it before your first answer. When it \
                 is not there yet, the coordinator is writing it: say so, go on, and look again \
                 later.\n",
                page.display()
            ),
            None => String::new(),
        };
        let research = self.research_root().map_or_else(
            |_| String::new(),
            |root| format!("- Research: `{}`\n", root.display()),
        );
        Some(format!(
            "# Where things are\n\n- Your page: `{}`. It is the only file you write.\n{product}\
             {research}- The project's folder, with its notes: `{}`. Repos in it are closed to \
             you.\n\n# How it started\n\nThe user's words:\n\n{}\n",
            kept.idea.file.display(),
            folder.display(),
            kept.words
        ))
    }

    /// Reads the page of `agent`'s idea again, if it is one.
    pub(crate) fn idea_worked(&mut self, agent: &AgentId) {
        let rows = &self.agents.rows;
        if rows
            .get(agent)
            .is_some_and(|r| r.agent.kind == AgentKind::Ideate)
            && let Some(id) = agent_idea(agent)
        {
            self.look_at_idea(id);
        }
    }

    fn look_at_idea(&mut self, id: IdeaId) {
        let Some(kept) = self.agents.ideas.all.get_mut(&id) else {
            return;
        };
        let before = kept.idea.clone();
        read_page(kept);
        if kept.idea != before {
            self.idea_changed(id);
        }
    }

    async fn send_idea(&mut self, id: IdeaId) -> Result<(), IdeaError> {
        let kept = self.agents.ideas.all.get(&id).ok_or(IdeaError::Closed)?;
        let file = kept.idea.file.clone();
        let again = kept.idea.sent_ms.is_some();
        let page = match std::fs::read_to_string(&file) {
            Ok(page) if !page.trim().is_empty() => page,
            Ok(_) => return Err(IdeaError::NoPage),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(IdeaError::NoPage),
            Err(e) => return Err(IdeaError::Read(file, e)),
        };
        let at = now_ms();
        self.db.idea_sent(id, page.clone(), at).await?;
        let Some(kept) = self.agents.ideas.all.get_mut(&id) else {
            return Err(IdeaError::Closed);
        };
        kept.sent = Some(page);
        kept.idea.sent_ms = Some(at);
        read_page(kept);
        let title = kept.idea.title.clone();
        self.idea_changed(id);
        self.activity(
            ActivityKind::Lifecycle,
            Some(&idea_agent(id)),
            format!("you sent the idea \"{title}\" to the coordinator"),
        );
        let what = if again {
            "the user changed an idea they sent you before, and sent it again"
        } else {
            "the user sent you an idea"
        };
        self.tell_coordinator(format!(
            "{what}: \"{title}\". Read its page, `{}`, and shape it as \"Shaping work\" says. It \
             was written without the code: keep what is marked decided, you may change what is \
             suggested if you say so, and find out what is unknown.",
            file.display()
        ));
        Ok(())
    }

    /// The chat of an idea is closed, and the idea with it. Its page stays.
    pub(crate) fn idea_closed(&mut self, agent: &AgentId) {
        let Some(id) = agent_idea(agent) else { return };
        if self.agents.ideas.all.remove(&id).is_some() {
            self.persist("a closed idea", self.db.close_idea(id));
            self.emit(Event::Idea(IdeaEvent::Removed(id)));
        }
    }

    fn idea_changed(&mut self, id: IdeaId) {
        if let Some(kept) = self.agents.ideas.all.get(&id) {
            self.emit(Event::Idea(IdeaEvent::Upserted(kept.idea.clone())));
        }
    }
}

/// The folder of `project`'s notes that Dovetail keeps.
fn notes_of(paths: &Paths, project: &Project) -> PathBuf {
    match &project.working_dir {
        Some(folder) => folder.join(".dovetail"),
        None => paths.project_dir(&project.id),
    }
}

/// `from` is merged into `into`, and Dovetail's folder for it is deleted: copies the idea pages
/// and the page on the product that are in it to the notes of `into`, over nothing. Returns the
/// ideas' folder before and after, if there were any.
pub(crate) fn keep_pages(
    paths: &Paths,
    from: &Project,
    into: &Project,
) -> std::io::Result<Option<(PathBuf, PathBuf)>> {
    if from.working_dir.is_some() {
        return Ok(None);
    }
    let (old, new) = (notes_of(paths, from), notes_of(paths, into));
    let product = old.join("product.md");
    if product.is_file() {
        let to = free(|n| match n {
            1 => new.join("product.md"),
            2 => new.join(format!("product-{}.md", from.id)),
            _ => new.join(format!("product-{}-{n}.md", from.id)),
        });
        std::fs::create_dir_all(&new)?;
        std::fs::copy(product, to)?;
    }
    let ideas = old.join("ideas");
    if !ideas.is_dir() {
        return Ok(None);
    }
    let to = free(|n| match n {
        1 => new.join("ideas").join(&from.id),
        _ => new.join("ideas").join(format!("{}-{n}", from.id)),
    });
    copy_folder(&ideas, &to)?;
    crate::research::ensure_exclude_for_root(into, &to);
    Ok(Some((ideas, to)))
}

fn copy_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// The first of the paths `name` gives for 1, 2, … that is not taken.
fn free(name: impl Fn(u32) -> PathBuf) -> PathBuf {
    let mut n = 1;
    while name(n).symlink_metadata().is_ok() {
        n += 1;
    }
    name(n)
}

/// Takes in what the page says now. One that cannot be read stays as it was.
fn read_page(kept: &mut Kept) {
    let page = match std::fs::read_to_string(&kept.idea.file) {
        Ok(page) => page,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            tracing::warn!("reading {}: {e}", kept.idea.file.display());
            return;
        }
    };
    kept.idea.changed = kept.sent.as_ref().is_some_and(|sent| *sent != page);
    kept.idea.page = page.chars().take(IDEA_PAGE_MAX).collect();
}
