//! A file named in the chat, on the page: read-only text, at the named line. The core reads it
//! and refuses what is outside the project; names and contents are untrusted, so both go to the
//! page as text with the characters nobody can see written out.

use dovetail_api::agent::AgentId;
use dovetail_api::code::worktree::{FileError, MAX_VIEWED_BYTES, WorktreeCommand, WorktreeEvent};
use dovetail_api::{Command, Event};
use serde::Serialize;

use super::home;
use crate::colour::{self, Kind};
use crate::format::visible;

/// The most lines the page holds at once.
const WINDOW: usize = 1000;
/// How many lines stand above the named one.
const ABOVE: u32 = 100;
/// The most characters of one line.
const LINE: usize = 2000;

/// A longer file (bytes) has no colours: they are looked for in all of it, once.
const COLOURED: usize = 60_000;

/// The file on the page.
#[derive(Debug, Clone)]
pub struct Looking {
    /// Who named it.
    agent: AgentId,
    /// The name, as written.
    path: String,
    /// The lines meant.
    marked: Option<(u32, u32)>,
    /// The first line on the page, counted from one.
    from: u32,
    /// Where the name leads.
    found: Option<String>,
    /// Its lines, or why they are not shown; `None` until the core has answered.
    content: Option<Result<Vec<Vec<Piece>>, FileError>>,
}

/// The page of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ViewedFile {
    /// Its name without the folders.
    pub name: String,
    /// Where it is, to copy.
    pub path: String,
    /// The same, shortened to show.
    pub place: String,
    /// The number of the first line in `lines`.
    pub from: u32,
    /// Some of its lines.
    pub lines: Vec<Vec<Piece>>,
    /// How many it has.
    pub total: u32,
    /// The first and last line meant.
    pub marked: Option<(u32, u32)>,
    /// It has not arrived.
    pub loading: bool,
    /// Why it is not shown.
    pub refused: Option<String>,
}

/// A part of a line in one colour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Piece {
    /// The class of its colour in `CodeBlock.css`; `None` for ordinary text.
    pub colour: Option<&'static str>,
    /// The text.
    pub text: String,
}

impl Looking {
    /// `path` as `agent` named it, and what asks the core for it.
    pub fn new(agent: AgentId, path: String, marked: Option<(u32, u32)>) -> (Self, Command) {
        let looking = Self {
            agent,
            path,
            marked,
            from: marked.map_or(1, |(line, _)| line.saturating_sub(ABOVE).max(1)),
            found: None,
            content: None,
        };
        let load = looking.load();
        (looking, load)
    }

    fn load(&self) -> Command {
        Command::Worktree(WorktreeCommand::LoadFile {
            agent: self.agent.clone(),
            path: self.path.clone(),
        })
    }

    /// The core is another one, or lost track: asks again if nothing has come.
    pub fn ask_again(&self) -> Option<Command> {
        self.content.is_none().then(|| self.load())
    }

    /// Shows the lines from `line` on.
    pub fn show_from(&mut self, line: u32) {
        let total = match &self.content {
            Some(Ok(lines)) => lines.len(),
            _ => 0,
        };
        let last = u32::try_from(total).unwrap_or(u32::MAX).max(1);
        self.from = line.clamp(1, last);
    }

    /// Takes what `event` answers. An answer for another file is dropped.
    pub fn take_in(&mut self, event: &Event) {
        let Event::Worktree(WorktreeEvent::FileLoaded {
            agent,
            path,
            found,
            file,
        }) = event
        else {
            return;
        };
        if *agent != self.agent || *path != self.path {
            return;
        }
        self.found = found.as_ref().map(|p| p.display().to_string());
        self.content = Some(match file {
            Ok(text) => Ok(lines(path, text)),
            Err(error) => Err(error.clone()),
        });
        self.show_from(self.from);
    }
}

/// The lines of `text`, a file named `path`, in their colours.
fn lines(path: &str, text: &str) -> Vec<Vec<Piece>> {
    let ending = path.rsplit(['/', '.']).next().unwrap_or_default();
    let text: Vec<_> = text.lines().map(shown).collect();
    let mut lines: Vec<Vec<Piece>> = Vec::with_capacity(text.len());
    let mut line = Vec::new();
    for (kind, part) in colour::pieces(ending, &text.join("\n"), COLOURED) {
        let colour = match kind {
            Kind::Plain => None,
            Kind::Comment => Some("c"),
            Kind::Word => Some("t"),
        };
        for (i, text) in part.split('\n').enumerate() {
            if i > 0 {
                lines.push(std::mem::take(&mut line));
            }
            if !text.is_empty() {
                line.push(Piece {
                    colour,
                    text: text.to_owned(),
                });
            }
        }
    }
    if !text.is_empty() {
        lines.push(line);
    }
    lines
}

/// One line as the page shows it.
fn shown(line: &str) -> String {
    match line.char_indices().nth(LINE) {
        Some((at, _)) => format!("{}…", visible(&line[..at])),
        None => visible(line),
    }
}

fn refusal(error: &FileError) -> String {
    let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    match error {
        FileError::Missing => "There is no such file. It may have been moved or removed.".into(),
        FileError::Outside => {
            "It is outside this project's folders, so Dovetail does not show it.".into()
        }
        FileError::NotAFile => "This is not a file. It may be a folder.".into(),
        FileError::TooLarge { bytes } => format!(
            "It is too large to show here: {:.1} MB, and the limit is {} MB.",
            mb(*bytes),
            mb(MAX_VIEWED_BYTES)
        ),
        FileError::NotText => "It is not a text file.".into(),
        FileError::Failed { reason } => format!("It could not be read: {}.", visible(reason)),
    }
}

/// The page for `looking`.
pub fn view(looking: &Looking) -> ViewedFile {
    let path = looking
        .found
        .clone()
        .unwrap_or_else(|| looking.path.clone());
    let name = path.rsplit('/').next().unwrap_or(&path);
    let lines = match &looking.content {
        Some(Ok(lines)) => lines.as_slice(),
        _ => &[],
    };
    let first = (looking.from as usize - 1).min(lines.len());
    let end = (first + WINDOW).min(lines.len());
    ViewedFile {
        name: visible(name),
        place: visible(&home::short(&path)),
        from: looking.from,
        lines: lines[first..end].to_vec(),
        total: u32::try_from(lines.len()).unwrap_or(u32::MAX),
        marked: looking.marked,
        loading: looking.content.is_none(),
        refused: match &looking.content {
            Some(Err(error)) => Some(refusal(error)),
            _ => None,
        },
        path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page shows a few lines of a long file, around the named one, and an answer for
    /// another file never lands in it.
    #[test]
    fn a_long_file_shows_a_window_and_takes_only_its_own_answer() {
        let agent = AgentId("coordinator".into());
        let (mut looking, _) = Looking::new(agent.clone(), "a.rs".into(), Some((2000, 2001)));
        let loaded = |path: &str, text: String| {
            Event::Worktree(WorktreeEvent::FileLoaded {
                agent: agent.clone(),
                path: path.into(),
                found: None,
                file: Ok(text),
            })
        };
        looking.take_in(&loaded("b.rs", "another".into()));
        assert!(view(&looking).loading);

        let text: String = (1..=5000).map(|n| format!("line {n}\n")).collect();
        looking.take_in(&loaded("a.rs", text));
        let page = view(&looking);
        assert_eq!((page.from, page.total), (1900, 5000));
        assert_eq!(
            (page.lines.len(), page.lines[0][0].text.as_str()),
            (WINDOW, "line 1900")
        );
    }
}
