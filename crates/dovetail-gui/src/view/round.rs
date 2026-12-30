//! A question on the page, or a round of them: what is asked, what is picked and what can be
//! sent. Everything from outside goes to the page as text, never as HTML, with the characters
//! nobody can see written out ([`format::visible`]).

use std::collections::BTreeMap;

use dovetail_api::Snapshot;
use dovetail_api::inbox::{InboxId, InboxItem, InboxKind, QuestionOption};
use serde::Serialize;

use super::{Opened, Shown, Tone, page, tone};
use crate::format::visible;

/// The questions on the page: one asked alone, or the open ones of a round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Round {
    /// The open project's id, for `Act`: every project counts its items from one.
    pub project: String,
    /// Who asks, for `Act`.
    pub agent: String,
    /// The same in words, such as "The coordinator asks you".
    pub who: String,
    /// The colour of a worker.
    pub tone: Option<Tone>,
    /// The question that is open, for `Act`; `None` when all of them are gone.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub item: Option<u64>,
    /// The questions that still wait, in the order they were asked.
    pub questions: Vec<Asked>,
    /// What to say when a question went away without the user's answer from here.
    pub gone: Option<String>,
    /// Those questions, so that what was typed for one can still be shown.
    #[cfg_attr(test, ts(type = "Array<number>"))]
    pub gone_items: Vec<u64>,
    /// The word on the button that sends what is picked, taking the recommended answer for the
    /// rest; `None` when that cannot be done.
    pub send: Option<String>,
}

/// One question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Asked {
    /// The inbox item, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub item: u64,
    /// Its first line.
    pub title: String,
    /// The rest of it.
    pub why: String,
    /// The answers it offers, the recommended one first. The number of one is its place here,
    /// counted from one.
    pub options: Vec<Choice>,
    /// The answer picked and not sent yet. The user's own words are as they typed them.
    pub picked: Option<String>,
    /// The picked answer is the user's own words, not one of the options.
    pub own: bool,
}

/// One answer a question offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Choice {
    /// The answer.
    pub label: String,
    /// Why, in one line.
    pub why: String,
    /// What the user reads beside it: what the agent recommends, or how it got there.
    pub hint: Option<String>,
    /// It is the one picked.
    pub picked: bool,
}

/// The open question `id`.
pub fn question(snap: &Snapshot, id: InboxId) -> Option<&InboxItem> {
    let item = snap.inbox.iter().find(|i| i.id == id)?;
    matches!(item.kind, InboxKind::Question { .. }).then_some(item)
}

/// The open questions that are answered together with `item`, in the order they were asked:
/// those of its round, or it alone.
pub fn together<'a>(snap: &'a Snapshot, item: &'a InboxItem) -> Vec<&'a InboxItem> {
    let Some(round) = item.round else {
        return vec![item];
    };
    let mut items: Vec<_> = snap
        .inbox
        .iter()
        .filter(|i| i.agent == item.agent && i.round == Some(round))
        .filter(|i| matches!(i.kind, InboxKind::Question { .. }))
        .collect();
    items.sort_by_key(|i| i.id);
    items
}

/// Where the page opens the round of `item`: its first question without a picked answer.
pub fn unanswered<'a>(
    snap: &'a Snapshot,
    picks: &BTreeMap<InboxId, String>,
    item: &'a InboxItem,
) -> &'a InboxItem {
    let mut together = together(snap, item).into_iter();
    together
        .find(|q| !picks.contains_key(&q.id))
        .unwrap_or(item)
}

/// The question that is open on the page: the one the user went to, or else the first of its
/// round that has no answer picked.
pub fn current<'a>(snap: &'a Snapshot, shown: &Shown) -> Option<&'a InboxItem> {
    let ids = &shown.round.as_ref()?.items;
    let page = shown.page?;
    let open: Vec<_> = ids.iter().filter_map(|id| question(snap, *id)).collect();
    open.iter()
        .find(|i| i.id == page)
        .or_else(|| open.iter().find(|i| !shown.picks.contains_key(&i.id)))
        .or(open.first())
        .copied()
}

/// The page for the questions that `shown` has open.
pub fn round(snap: &Snapshot, shown: &Shown, opened: &Opened) -> Round {
    let open: Vec<_> = opened
        .items
        .iter()
        .filter_map(|id| question(snap, *id))
        .collect();
    let gone_items: Vec<_> = opened
        .items
        .iter()
        .filter(|id| question(snap, **id).is_none())
        .map(|id| id.0)
        .collect();
    let gone = gone_items.len();
    let gone = (gone > 0).then(|| match (opened.items.len(), gone, open.len()) {
        (1, ..) => "This question was answered elsewhere or taken back.".into(),
        (_, _, 0) => "These questions were answered elsewhere or taken back.".into(),
        (_, 1, _) => "One question of this round was answered elsewhere or taken back.".into(),
        (_, n, _) => format!("{n} questions of this round were answered elsewhere or taken back."),
    });
    Round {
        project: snap
            .project
            .as_ref()
            .map_or_else(String::new, |p| p.id.0.clone()),
        agent: opened.agent.0.clone(),
        who: format!("{} asks you", page::name(snap, &opened.agent)),
        tone: tone(snap, &opened.agent),
        item: current(snap, shown).map(|i| i.id.0),
        send: send_word(&open, &shown.picks),
        questions: open.iter().map(|i| asked(i, &shown.picks)).collect(),
        gone,
        gone_items,
    }
}

/// What the button that sends says: it can when every question without a pick recommends an
/// answer.
fn send_word(open: &[&InboxItem], picks: &BTreeMap<InboxId, String>) -> Option<String> {
    let unpicked = open.iter().filter(|i| !picks.contains_key(&i.id));
    if open.is_empty() || unpicked.clone().any(|i| recommended(i).is_none()) {
        return None;
    }
    let word = match (open.len(), unpicked.count()) {
        (1, 0) => "Send the answer",
        (_, 0) => "Send the answers",
        (1, _) => "Agree",
        (n, left) if n == left => "Agree with all",
        _ => "Agree with the rest",
    };
    Some(word.into())
}

/// The answer the agent would pick. One that was added later is not it.
pub fn recommended(item: &InboxItem) -> Option<&QuestionOption> {
    item.options.first().filter(|o| o.mark.is_none())
}

fn asked(item: &InboxItem, picks: &BTreeMap<InboxId, String>) -> Asked {
    let InboxKind::Question { text } = &item.kind else {
        unreachable!("only questions are asked");
    };
    let text = visible(text.trim());
    let (title, why) = text.split_once('\n').unwrap_or((&text, ""));
    let picked = picks.get(&item.id);
    let choice = |(i, option): (usize, &QuestionOption)| Choice {
        label: visible(&option.label),
        why: visible(&option.why),
        hint: match option.mark {
            Some(mark) => Some(mark.word().into()),
            None => (i == 0).then(|| "what I would pick".into()),
        },
        picked: picked == Some(&option.label),
    };
    let options: Vec<_> = item.options.iter().enumerate().map(choice).collect();
    let own = picked.is_some() && !options.iter().any(|o| o.picked);
    Asked {
        item: item.id.0,
        title: title.into(),
        why: why.trim().into(),
        own,
        // Only what an agent wrote is escaped: the user's own words go back into their field.
        picked: picked.map(|p| if own { p.clone() } else { visible(p) }),
        options,
    }
}
