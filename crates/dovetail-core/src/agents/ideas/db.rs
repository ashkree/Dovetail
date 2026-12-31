//! Ideas in `state.db` (ADR 0040).

use std::path::PathBuf;

use dovetail_api::agents::idea::{Idea, IdeaId};
use rusqlite::params;

use super::Kept;
use crate::storage::{Db, Pending};

impl Db {
    /// The ideas that are not closed, their pages not read yet.
    pub(super) fn load_ideas(&self) -> Pending<Vec<Kept>> {
        self.run(|c, _| {
            let mut found = c.state()?.prepare(
                "SELECT id, title, file, sent, sent_ms, words FROM ideas \
                 WHERE closed_ms IS NULL ORDER BY id",
            )?;
            let ideas = found.query_map([], |r| {
                Ok(Kept {
                    idea: Idea {
                        id: IdeaId(r.get(0)?),
                        title: r.get(1)?,
                        file: PathBuf::from(r.get::<_, String>(2)?),
                        page: String::new(),
                        sent_ms: r.get(4)?,
                        changed: false,
                    },
                    words: r.get(5)?,
                    sent: r.get(3)?,
                })
            })?;
            Ok(ideas.collect::<Result<_, _>>()?)
        })
    }

    /// Stores a new idea (its `id` is ignored), started with `words`, and returns its id.
    pub(super) fn insert_idea(&self, idea: Idea, words: String) -> Pending<IdeaId> {
        self.run(move |c, now| {
            let c = c.state()?;
            c.execute(
                "INSERT INTO ideas (title, words, file, created_ms) VALUES (?1, ?2, ?3, ?4)",
                params![idea.title, words, idea.file.to_string_lossy(), now],
            )?;
            Ok(IdeaId(c.last_insert_rowid()))
        })
    }

    /// The user sent an idea on, when its page said `page`.
    pub(super) fn idea_sent(&self, id: IdeaId, page: String, at_ms: i64) -> Pending<()> {
        self.run(move |c, _| {
            c.state()?.execute(
                "UPDATE ideas SET sent = ?2, sent_ms = ?3 WHERE id = ?1",
                params![id.0, page, at_ms],
            )?;
            Ok(())
        })
    }

    /// The pages in folder `from` are in `to` now.
    pub(crate) fn idea_pages_moved(&self, from: PathBuf, to: PathBuf) -> Pending<()> {
        self.run(move |c, _| {
            let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
            c.state()?.execute(
                "UPDATE ideas SET file = ?2 || substr(file, length(?1) + 1) \
                 WHERE substr(file, 1, length(?1) + 1) = ?1 || '/'",
                params![from, to],
            )?;
            Ok(())
        })
    }

    pub(super) fn close_idea(&self, id: IdeaId) -> Pending<()> {
        self.run(move |c, now| {
            c.state()?.execute(
                "UPDATE ideas SET closed_ms = ?2 WHERE id = ?1",
                params![id.0, now],
            )?;
            Ok(())
        })
    }
}
