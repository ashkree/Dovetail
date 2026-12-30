//! A research task on the page: while it is researched, its questions and what was found; once
//! written, the report, and behind each number in it the source.
//!
//! The text comes in answers that the snapshot does not keep, so [`Reading`] holds it while the
//! task is on the page. Reports, findings and sources are written from what was read on the web:
//! they reach the page as text, or as HTML from [`format`](crate::format).

use std::collections::BTreeMap;

use dovetail_api::agent::AgentKind;
use dovetail_api::inbox::{InboxItem, InboxKind};
use dovetail_api::research::{
    Evidence, FindingSummary, ProposalKind, ResearchCommand, ResearchContent, ResearchEvent,
    ResearchListing, ResearchSummary, ResearchWhat, RoundSummary, SourceKind, SourceSummary,
};
use dovetail_api::task::TaskId;
use dovetail_api::{Command, Event, Snapshot};
use serde::Serialize;

use super::home;
use crate::format::{self, is_web_link, visible};

/// The most of one report or full text that is shown, in bytes.
const MOST: usize = 200 * 1024;
/// The most of a source or a finding that stands under a sentence, in characters.
const EXCERPT: usize = 600;

/// The research task on the page, and what has been read of it.
#[derive(Debug, Clone)]
pub struct Reading {
    /// The task.
    pub task: TaskId,
    /// The page made way for the chat.
    pub away: bool,
    /// What is written in the message box is about the report.
    pub about: bool,
    /// The findings and sources asked for, told by what the snapshot said then.
    asked_listing: Option<(u32, u32, usize)>,
    /// The report asked for, told by when it was written.
    asked_report: Option<i64>,
    listing: Option<ResearchListing>,
    /// The report as HTML, and what it cites in the order of the numbers.
    report: Option<(String, Vec<Evidence>)>,
    /// What stands under a number; `None` until it has arrived.
    notes: BTreeMap<Evidence, Option<Note>>,
    /// What is open whole, as HTML once it has arrived.
    full: Option<(Evidence, Option<String>)>,
    /// Why something that was asked for did not come.
    failed: Option<String>,
}

fn what(cite: Evidence) -> ResearchWhat {
    match cite {
        Evidence::Finding(id) => ResearchWhat::Finding(id),
        Evidence::Source(id) => ResearchWhat::Source(id),
    }
}

impl Reading {
    /// `task`, newly on the page.
    pub fn new(task: TaskId) -> Self {
        Self {
            task,
            away: false,
            about: true,
            asked_listing: None,
            asked_report: None,
            listing: None,
            report: None,
            notes: BTreeMap::new(),
            full: None,
            failed: None,
        }
    }

    fn load(&self, what: ResearchWhat) -> Command {
        Command::Research(ResearchCommand::Load {
            task: self.task,
            what,
        })
    }

    /// What has to be asked for now that the snapshot says this: each thing once, and again
    /// when it has changed.
    pub fn wanted(&mut self, snap: &Snapshot) -> Vec<Command> {
        let Some(summary) = summary(snap, self.task) else {
            return Vec::new();
        };
        let mut wanted = Vec::new();
        let found = (summary.findings, summary.sources, summary.rounds.len());
        // Before the first round there is nothing to list.
        if (summary.findings > 0 || summary.report_ms.is_some())
            && self.asked_listing != Some(found)
        {
            self.asked_listing = Some(found);
            wanted.push(self.load(ResearchWhat::Listing));
        }
        if summary.report_ms.is_some() && self.asked_report != summary.report_ms {
            self.asked_report = summary.report_ms;
            self.failed = None;
            wanted.push(self.load(ResearchWhat::Report));
        }
        wanted
    }

    /// The core is another one, or lost track: what was asked for may never come.
    pub fn ask_again(&mut self) {
        self.asked_listing = None;
        self.asked_report = None;
        self.notes.retain(|_, note| note.is_some());
        if matches!(self.full, Some((_, None))) {
            self.full = None;
        }
    }

    /// Takes what `event` answers. An answer for another task, or for something that is no
    /// longer wanted, is dropped.
    pub fn take_in(&mut self, event: &Event) {
        if let Event::App(dovetail_api::app::AppEvent::CommandFailed { message }) = event {
            // The core does not say which command failed. Whatever still waits says why it
            // may not come; an answer that does come replaces this.
            if self.waits() {
                self.failed = Some(visible(message));
            }
            return;
        }
        let Event::Research(ResearchEvent::Loaded {
            task,
            what: asked,
            content,
        }) = event
        else {
            return;
        };
        if *task != self.task {
            return;
        }
        match content {
            ResearchContent::Listing(listing) => self.listing = Some(listing.clone()),
            ResearchContent::Document(document) => {
                let text = &document.markdown;
                if *asked == ResearchWhat::Report {
                    let (mut html, cited) = format::report(cut(text));
                    if text.len() > MOST {
                        html.push_str(&format::typed(CUT));
                    }
                    self.report = Some((html, cited));
                }
                for (cite, note) in &mut self.notes {
                    if what(*cite) == *asked {
                        *note = Some(excerpt(*cite, text));
                    }
                }
                if let Some((cite, html)) = &mut self.full
                    && what(*cite) == *asked
                {
                    let body = body(text);
                    let mut whole = format::markdown(cut(body));
                    if body.len() > MOST {
                        whole.push_str(&format::typed(CUT));
                    }
                    *html = Some(whole);
                }
            }
        }
        self.failed = None;
    }

    /// Something was asked for and has not come.
    fn waits(&self) -> bool {
        (self.asked_report.is_some() && self.report.is_none())
            || (self.asked_listing.is_some() && self.listing.is_none())
            || self.notes.values().any(Option::is_none)
            || matches!(self.full, Some((_, None)))
    }

    /// Reads what stands under the number of `cite`.
    pub fn look(&mut self, cite: Evidence) -> Option<Command> {
        if self.notes.contains_key(&cite) {
            return None;
        }
        self.notes.insert(cite, None);
        self.failed = None;
        Some(self.load(what(cite)))
    }

    /// Opens all of `cite`, or with `None` goes back to the report.
    pub fn whole(&mut self, cite: Option<Evidence>) -> Option<Command> {
        self.full = cite.map(|cite| (cite, None));
        self.failed = None;
        cite.map(|cite| self.load(what(cite)))
    }
}

const CUT: &str = "The rest is too long to show here.";

/// The first [`MOST`] bytes of `text`.
fn cut(text: &str) -> &str {
    &text[..text.floor_char_boundary(MOST)]
}

/// `text` without the front matter the core writes above a finding or a source.
fn body(text: &str) -> &str {
    let after = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"));
    after.map_or(text, |(_, body)| body.trim_start())
}

/// What a finding or a source says, short. The core writes both files
/// (`dovetail-core`, `research/files.rs`).
fn excerpt(cite: Evidence, text: &str) -> Note {
    let body = body(text);
    let (what, says) = match cite {
        Evidence::Finding(_) => {
            let says = body
                .split_once("## Report\n")
                .map_or(body, |(_, says)| says);
            let says = says
                .rsplit_once("\n## Sources")
                .map_or(says, |(says, _)| says);
            ("What the helper reported".to_owned(), says)
        }
        Evidence::Source(_) => {
            // The note that says what kind of text this is, then the text in a fence.
            let what = body.lines().find_map(|line| line.strip_prefix("> "));
            let fence = body.lines().find(|line| line.starts_with("```"));
            let says = fence.and_then(|open| {
                let ticks = open.trim_end_matches("text");
                let after = body.split_once(&format!("{open}\n"))?.1;
                Some(
                    after
                        .rsplit_once(&format!("\n{ticks}"))
                        .map_or(after, |(says, _)| says),
                )
            });
            (
                what.unwrap_or("What the helper saw").to_owned(),
                says.unwrap_or(body),
            )
        }
    };
    let says = says.trim();
    let mut short: String = says.chars().take(EXCERPT).collect();
    if short.len() < says.len() {
        short.push('…');
    }
    Note {
        what: visible(&what),
        text: visible(&short),
    }
}

/// The page of a research task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Report {
    /// The task's number, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub task: i64,
    /// The open project's id, for `Act`.
    pub project: String,
    /// The coordinator, whose files the report names.
    pub agent: String,
    /// The question.
    pub title: String,
    /// It is being researched now.
    pub running: bool,
    /// There is a report, here or on its way.
    pub written: bool,
    /// The report, ready to insert.
    pub html: Option<String>,
    /// Why something did not load.
    pub failed: Option<String>,
    /// The rounds of research: what each was asked.
    pub rounds: Vec<Brief>,
    /// What the helpers found, oldest first.
    pub findings: Vec<Found>,
    /// Every finding and source: the cited ones first, in the order of their numbers.
    pub cites: Vec<Cite>,
    /// What is open whole.
    pub full: Option<Full>,
    /// Ideas and decisions that wait for the user's yes.
    pub proposals: Vec<Proposal>,
}

/// One round of research: what was asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Brief {
    /// Its number within the task.
    pub n: u32,
    /// What was asked, in the user's words.
    pub text: String,
    /// Whether it is being worked on.
    pub state: Stage,
}

/// Where a round stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Helpers work on it.
    Run,
    /// It waits for the round before it.
    Wait,
    /// Closed.
    Done,
}

/// What one helper found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Found {
    /// Its id, `F<n>`, in [`Report::cites`].
    pub id: String,
    /// The round it was filed under; `None` outside one.
    pub round: Option<u32>,
    /// What it read, as ids in [`Report::cites`].
    pub sources: Vec<String>,
}

/// A finding or a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Cite {
    /// `F<n>` or `S<n>`, as the report writes it.
    pub id: String,
    /// Its number in the report; `None` if the report does not cite it.
    pub n: Option<u32>,
    /// What it is.
    pub title: String,
    /// Where it is from.
    pub place: String,
    /// Its web page.
    pub url: Option<String>,
    /// Its file.
    pub file: Option<String>,
    /// The report names it, and there is no such thing.
    pub missing: bool,
    /// What it says, short, once asked for.
    pub note: Option<Note>,
}

/// What stands under a number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Note {
    /// What kind of text this is.
    pub what: String,
    /// The text.
    pub text: String,
}

/// A finding or a source, whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Full {
    /// Its id in [`Report::cites`].
    pub id: String,
    /// It, ready to insert; `None` until it has arrived.
    pub html: Option<String>,
}

/// An idea or a decision the coordinator wants a yes for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Proposal {
    /// The inbox item, for `Act`.
    #[cfg_attr(test, ts(type = "number"))]
    pub item: u64,
    /// An idea, not a decision.
    pub idea: bool,
    /// It, in one line.
    pub text: String,
    /// Why, if said.
    pub why: Option<String>,
    /// What was not taken, each with why.
    pub rejected: Vec<String>,
}

/// The research of `task`.
pub fn summary(snap: &Snapshot, task: TaskId) -> Option<&ResearchSummary> {
    snap.research.iter().find(|r| r.task == task)
}

/// The proposals that wait for the user about `task`.
pub fn proposals(snap: &Snapshot, task: TaskId) -> impl Iterator<Item = &InboxItem> {
    snap.inbox.iter().filter(
        move |item| matches!(&item.kind, InboxKind::Proposal { task: of, .. } if *of == task),
    )
}

/// The task's title in one line, for the user and for the message about it.
pub fn title(snap: &Snapshot, task: TaskId) -> String {
    let task = snap.tasks.iter().find(|t| t.id == task);
    let title = task.map_or("This research is gone", |t| t.title.as_str());
    visible(title.lines().next().unwrap_or_default())
}

/// The page for `reading`.
pub fn view(snap: &Snapshot, reading: &Reading) -> Report {
    let summary = summary(snap, reading.task);
    let rounds = summary.map_or(&[][..], |s| &s.rounds);
    let listing = reading.listing.as_ref();
    let findings = listing.map_or(&[][..], |l| &l.findings);
    let coordinator = snap
        .agents
        .iter()
        .find(|a| a.kind == AgentKind::Coordinator);
    Report {
        task: reading.task.0,
        project: snap
            .project
            .as_ref()
            .map_or_else(String::new, |p| p.id.0.clone()),
        agent: coordinator.map_or_else(String::new, |a| a.id.0.clone()),
        title: title(snap, reading.task),
        running: summary.is_some_and(|s| s.open_round().is_some()),
        written: summary.is_some_and(|s| s.report_ms.is_some()),
        html: reading.report.as_ref().map(|(html, _)| html.clone()),
        failed: reading.failed.clone(),
        rounds: rounds.iter().map(brief).collect(),
        findings: findings.iter().map(found).collect(),
        cites: cites(reading),
        full: reading.full.as_ref().map(|(cite, html)| Full {
            id: cite.to_string(),
            html: html.clone(),
        }),
        proposals: proposals(snap, reading.task).filter_map(proposal).collect(),
    }
}

fn brief(round: &RoundSummary) -> Brief {
    Brief {
        n: round.n,
        text: visible(&round.brief),
        state: match (round.queued, round.closed_ms) {
            (true, _) => Stage::Wait,
            (false, None) => Stage::Run,
            (false, Some(_)) => Stage::Done,
        },
    }
}

fn found(finding: &FindingSummary) -> Found {
    Found {
        id: Evidence::Finding(finding.id).to_string(),
        round: finding.round,
        sources: finding
            .sources
            .iter()
            .map(|id| Evidence::Source(*id).to_string())
            .collect(),
    }
}

fn cites(reading: &Reading) -> Vec<Cite> {
    let cited = reading.report.as_ref().map_or(&[][..], |(_, cited)| cited);
    let listing = reading.listing.as_ref();
    let all = listing.into_iter().flat_map(|l| {
        let findings = l.findings.iter().map(|f| Evidence::Finding(f.id));
        findings.chain(l.sources.iter().map(|s| Evidence::Source(s.id)))
    });
    let numbered = cited.iter().enumerate();
    let numbered = numbered.map(|(at, id)| (u32::try_from(at + 1).ok(), *id));
    let others = all.filter(|id| !cited.contains(id)).map(|id| (None, id));
    numbered
        .chain(others)
        .map(|(n, id)| {
            let mut cite = listing.map_or_else(Cite::default, |l| named(l, id));
            cite.id = id.to_string();
            cite.n = n;
            cite.note = reading.notes.get(&id).cloned().flatten();
            cite
        })
        .collect()
}

impl Default for Cite {
    fn default() -> Self {
        Self {
            id: String::new(),
            n: None,
            title: "Loading".into(),
            place: String::new(),
            url: None,
            file: None,
            missing: false,
            note: None,
        }
    }
}

/// What `listing` knows about `id`.
fn named(listing: &ResearchListing, id: Evidence) -> Cite {
    let found = match id {
        Evidence::Finding(id) => listing.findings.iter().find(|f| f.id == id).map(finding),
        Evidence::Source(id) => listing.sources.iter().find(|s| s.id == id).map(source),
    };
    found.unwrap_or_else(|| Cite {
        title: "This source is missing".into(),
        place: format!("The report names {id}, and there is no such thing here."),
        missing: true,
        ..Cite::default()
    })
}

fn finding(finding: &FindingSummary) -> Cite {
    // The label is the helper's job as a file name: "can-a-web-page-do-it".
    let words = finding.label.replace('-', " ");
    let mut chars = words.chars();
    let title = chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    });
    let read = finding.sources.len();
    Cite {
        title: visible(&title),
        place: format!(
            "A helper's findings · {read} source{}",
            if read == 1 { "" } else { "s" }
        ),
        ..Cite::default()
    }
}

fn source(source: &SourceSummary) -> Cite {
    let locator = source.locator.lines().next().unwrap_or_default();
    let mut cite = Cite::default();
    let (title, place) = match source.kind {
        SourceKind::Web => {
            cite.url = is_web_link(locator).then(|| locator.to_owned());
            let address = locator.split_once("://").map_or(locator, |(_, rest)| rest);
            let address = address.trim_start_matches("www.").trim_end_matches('/');
            (address.to_owned(), "Web page".to_owned())
        }
        SourceKind::File => {
            cite.file = Some(source.locator.clone());
            let name = locator.rsplit('/').next().unwrap_or(locator);
            (name.to_owned(), home::short(locator))
        }
        SourceKind::Search => (format!("Search: {locator}"), "Web search".to_owned()),
    };
    let failed = if source.is_error {
        " · could not be read"
    } else {
        ""
    };
    // With its id, so that the user can name it to the coordinator.
    cite.place = visible(&format!("{place} · S{}{failed}", source.id.0));
    cite.title = visible(&title);
    cite
}

fn proposal(item: &InboxItem) -> Option<Proposal> {
    let InboxKind::Proposal {
        kind,
        text,
        why,
        alternatives,
        ..
    } = &item.kind
    else {
        return None;
    };
    Some(Proposal {
        item: item.id.0,
        idea: *kind == ProposalKind::Idea,
        text: visible(text),
        why: why.as_deref().map(visible),
        rejected: alternatives
            .iter()
            .map(|a| match &a.why_not {
                Some(why_not) => visible(&format!("{}, because {why_not}", a.option)),
                None => visible(&a.option),
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use dovetail_api::research::{ResearchDocument, SourceId};

    /// What was asked for on one page must not show on another.
    #[test]
    fn a_late_answer_for_another_task_or_source_is_dropped() {
        let loaded = |task, what, text: &str| {
            Event::Research(ResearchEvent::Loaded {
                task: TaskId(task),
                what,
                content: ResearchContent::Document(ResearchDocument::text(None, text.into())),
            })
        };
        let mut reading = Reading::new(TaskId(2));
        reading.take_in(&loaded(1, ResearchWhat::Report, "Another task's report"));
        assert!(reading.report.is_none());
        reading.take_in(&loaded(2, ResearchWhat::Report, "Its own [S4]"));
        assert!(reading.report.is_some());

        let asked = Evidence::Source(SourceId(4));
        reading.look(asked);
        let other = ResearchWhat::Source(SourceId(5));
        reading.take_in(&loaded(2, other, "> x\n\n```text\nno\n```\n"));
        assert_eq!(reading.notes.get(&asked), Some(&None));
        let file = "---\nsource: S4\n---\n\n# S4 — x\n\n> What the agent saw.\n\n```text\nThe <b>page</b>.\n```\n";
        reading.take_in(&loaded(2, ResearchWhat::Source(SourceId(4)), file));
        let note = reading
            .notes
            .get(&asked)
            .cloned()
            .flatten()
            .expect("a note");
        assert_eq!(note.what, "What the agent saw.");
        assert_eq!(note.text, "The <b>page</b>.");

        // A full text that was closed again takes no answer.
        reading.whole(Some(asked));
        reading.whole(None);
        reading.take_in(&loaded(2, ResearchWhat::Source(SourceId(4)), file));
        assert!(reading.full.is_none());
    }
}
