//! A conversation as lines: speaker labels, markdown bodies, one dim line per turn of tool
//! activity, blank rows between entries, folded and truncated turns, older turns dimmed.

use std::collections::{HashMap, HashSet};

use dovetail_api::agents::conversation::{ConversationEntry, EntryId, EntryKind};
use jiff::tz::TimeZone;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::markdown::{self, CODE_CONTINUATION, CODE_INDENT};
use super::wrap::{wrap_spans, wrap_verbatim};
use crate::fmt;
use crate::theme::Theme;
use unicode_width::UnicodeWidthStr;

/// An assistant reply longer than this many lines is cut with a "show more" line.
pub const MAX_ENTRY_LINES: usize = 60;
/// Lines of a cut reply that stay visible.
const KEEP_LINES: usize = 40;

/// A user prompt and everything the agent did until the next prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    /// Index of its first line in [`Transcript::lines`].
    pub start_line: usize,
    /// The id of its first entry; identifies the turn for folding.
    pub key: EntryId,
    /// Every entry in it.
    pub entries: Vec<EntryId>,
}

/// The lines one entry occupies, its header and trailing blank rows included, so a row of the
/// view maps to the entry under it. A folded turn's "entries folded" line belongs to the turn's
/// first entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntrySpan {
    /// The entry.
    pub id: EntryId,
    /// First line.
    pub start: usize,
    /// One past the last line.
    pub end: usize,
}

/// The entry whose lines include `row` (the last entry when `row` is past the end).
pub fn entry_at(spans: &[EntrySpan], row: usize) -> Option<EntryId> {
    spans
        .iter()
        .find(|s| row >= s.start && row < s.end)
        .or(spans.last())
        .map(|s| s.id)
}

/// The reply a reader is on: the last assistant entry. The length rule never cuts it.
pub fn newest_reply(entries: &[ConversationEntry]) -> Option<EntryId> {
    entries
        .iter()
        .rfind(|e| e.kind == EntryKind::Assistant)
        .map(|e| e.id)
}

/// A code block in a rendered [`Transcript`], with line indices in [`Transcript::lines`] space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptCodeBlock {
    /// The entry that owns this code block.
    pub entry: EntryId,
    /// Language label from a fenced block, if any.
    pub lang: Option<String>,
    /// Exact raw code text without fences, leading indent, or wrap marks.
    pub raw: String,
    /// Line index of the header line in [`Transcript::lines`].
    pub header_line: usize,
    /// First body line index in [`Transcript::lines`] (inclusive).
    pub start_line: usize,
    /// One past the last body line index in [`Transcript::lines`] (exclusive).
    pub end_line: usize,
}

/// A rendered conversation.
#[derive(Debug, Default)]
pub struct Transcript {
    /// All lines, oldest first.
    pub lines: Vec<Line<'static>>,
    /// The turns, oldest first.
    pub turns: Vec<Turn>,
    /// Which lines belong to which entry, oldest first.
    pub spans: Vec<EntrySpan>,
    /// Visible code blocks, oldest first.
    pub code_blocks: Vec<TranscriptCodeBlock>,
}

struct Cached {
    /// The [`build`] that last used it; older entries are dropped when a build ends.
    used: u64,
    text_len: usize,
    width: usize,
    rendered: markdown::Rendered,
}

/// Rendered markdown per entry, so a finished reply is parsed once, not on every frame. One
/// cache per agent: entry ids are only unique within a conversation.
#[derive(Default)]
pub struct Cache {
    entries: HashMap<EntryId, Cached>,
    /// Counts builds, so entries no longer in the conversation (trimmed away) do not stay.
    build: u64,
}

impl Cache {
    fn markdown(
        &mut self,
        entry: &ConversationEntry,
        width: usize,
        theme: &Theme,
    ) -> &markdown::Rendered {
        let build = self.build;
        let cached = self.entries.entry(entry.id).or_insert_with(|| Cached {
            used: build,
            text_len: entry.text.len(),
            width,
            rendered: markdown::render_with_blocks(&entry.text, width, theme),
        });
        if cached.text_len != entry.text.len() || cached.width != width {
            cached.text_len = entry.text.len();
            cached.width = width;
            cached.rendered = markdown::render_with_blocks(&entry.text, width, theme);
        }
        cached.used = build;
        &cached.rendered
    }

    /// Drops what the build that just ran did not use.
    fn end_build(&mut self) {
        let build = self.build;
        self.entries.retain(|_, c| c.used == build);
    }

    /// Entries held, for the memory test.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// What [`build`] needs besides the entries.
pub struct Params<'a> {
    /// Width of the reading column.
    pub width: usize,
    /// Colours.
    pub theme: &'a Theme,
    /// Time zone for the labels.
    pub tz: &'a TimeZone,
    /// Name shown on the agent's replies.
    pub agent: &'a str,
    /// The reply still being written, if the agent is mid-turn.
    pub streaming: Option<EntryId>,
    /// Turns folded to one line, by their first entry.
    pub folded: &'a HashSet<EntryId>,
    /// Replies shown in full despite their length.
    pub expanded: &'a HashSet<EntryId>,
    /// Replies the user cut with `zc`, even the newest one or a shorter one.
    pub collapsed: &'a HashSet<EntryId>,
    /// The reply being read ([`newest_reply`]); only the user's `zc` cuts it.
    pub newest: Option<EntryId>,
}

/// Renders `entries`.
pub fn build(entries: &[ConversationEntry], p: &Params, cache: &mut Cache) -> Transcript {
    cache.build += 1;
    let mut groups: Vec<Vec<&ConversationEntry>> = Vec::new();
    for entry in entries {
        if entry.kind == EntryKind::User || groups.is_empty() {
            groups.push(Vec::new());
        }
        if let Some(group) = groups.last_mut() {
            group.push(entry);
        }
    }

    let mut out = Transcript::default();
    let last = groups.len().saturating_sub(1);
    // Every entry ends with a blank row; each message adds one more, so two blank rows come
    // above each header (one at the very top) and a change of speaker stands apart from the
    // rows between one speaker's entries.
    let mut speaker: Option<Speaker> = None;
    for (index, group) in groups.iter().enumerate() {
        let Some(first) = group.first() else { continue };
        out.lines.push(Line::default());
        out.turns.push(Turn {
            start_line: out.lines.len() - 1,
            key: first.id,
            entries: group.iter().map(|e| e.id).collect(),
        });
        let folded = p.folded.contains(&first.id);
        let older = index < last;
        for (at, entry) in group.iter().enumerate() {
            // The turn's leading blank row belongs to its first entry.
            let start = if at == 0 {
                out.lines.len() - 1
            } else {
                out.lines.len()
            };
            if folded && entry.kind != EntryKind::User {
                let hidden = group.iter().filter(|e| e.kind != EntryKind::User).count();
                if hidden > 0 {
                    out.lines.push(Line::from(Span::styled(
                        format!("▸ {hidden} entries folded · zo to unfold"),
                        p.theme.dim(),
                    )));
                    out.lines.push(Line::default());
                }
                // The fold line joins the span of the prompt above it.
                let end = out.lines.len();
                match out.spans.last_mut().filter(|_| at > 0) {
                    Some(span) => span.end = end,
                    None => out.spans.push(EntrySpan {
                        id: entry.id,
                        start,
                        end,
                    }),
                }
                break;
            }
            let who = Speaker::of(entry.kind);
            let mut lines = Vec::new();
            if speaker != Some(who) {
                // The first entry's extra blank row came with its turn.
                if at > 0 {
                    out.lines.push(Line::default());
                }
                speaker = Some(who);
                // The marker shows while any entry of this message is still being written.
                let streaming = group[at..]
                    .iter()
                    .take_while(|e| Speaker::of(e.kind) == who)
                    .any(|e| p.streaming == Some(e.id));
                lines.push(header(who, entry, p, streaming));
                // A blank row parts the header from the text under it.
                lines.push(Line::default());
            }
            let body_offset = out.lines.len() + lines.len();
            let (mut body_lines, entry_blocks) = entry_lines(entry, p, cache);
            lines.append(&mut body_lines);
            if older {
                dim(&mut lines, p.theme);
            }
            out.lines.append(&mut lines);
            for block in entry_blocks {
                out.code_blocks.push(TranscriptCodeBlock {
                    entry: entry.id,
                    lang: block.lang,
                    raw: block.raw,
                    header_line: body_offset + block.header_line,
                    start_line: body_offset + block.start_line,
                    end_line: body_offset + block.end_line,
                });
            }
            out.lines.push(Line::default());
            out.spans.push(EntrySpan {
                id: entry.id,
                start,
                end: out.lines.len(),
            });
        }
    }
    cache.end_build();
    out
}

/// Who a message is from. Tool summaries and notices belong to the agent's message; local `!`
/// shell commands get their own header so they never read as agent output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Speaker {
    You,
    Agent,
    Shell,
}

impl Speaker {
    fn of(kind: EntryKind) -> Self {
        match kind {
            EntryKind::User => Self::You,
            EntryKind::Shell => Self::Shell,
            EntryKind::Assistant
            | EntryKind::ToolSummary
            | EntryKind::Notice
            | EntryKind::ToAgent
            | EntryKind::AgentMessage => Self::Agent,
        }
    }
}

/// The rule that opens a message, `── You · 10:14 ────…`, as wide as the reading column.
fn header(who: Speaker, entry: &ConversationEntry, p: &Params, streaming: bool) -> Line<'static> {
    let theme = p.theme;
    let (name, colour, rule) = match who {
        Speaker::You => ("You", theme.speaker_you, theme.speaker_you_rule),
        Speaker::Agent => (p.agent, theme.speaker_agent, theme.speaker_agent_rule),
        Speaker::Shell => ("Shell", theme.needs_you, theme.dim),
    };
    let rule = theme.fg(rule);
    let mut spans = vec![
        Span::styled("── ", rule),
        Span::styled(
            name.to_string(),
            theme.fg(colour).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" · {}", fmt::hhmm(entry.at_ms, p.tz)), rule),
    ];
    if streaming {
        spans.push(Span::styled(" ◐", theme.fg(theme.working)));
    }
    let used: usize = spans.iter().map(Span::width).sum();
    let fill = p.width.saturating_sub(used + 1).max(2);
    spans.push(Span::styled(format!(" {}", "─".repeat(fill)), rule));
    Line::from(spans)
}

/// Attachment chips laid out two spaces apart, a chip never split across rows.
pub fn chip_lines(chips: Vec<Span<'static>>, width: usize) -> Vec<Line<'static>> {
    let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
    let mut used = 0;
    for chip in chips {
        let w = chip.width();
        match rows.last_mut() {
            Some(row) if used + 2 + w <= width => {
                row.push(Span::raw("  "));
                row.push(chip);
                used += 2 + w;
            }
            _ => {
                rows.push(vec![chip]);
                used = w;
            }
        }
    }
    rows.into_iter().map(Line::from).collect()
}

fn entry_lines(
    entry: &ConversationEntry,
    p: &Params,
    cache: &mut Cache,
) -> (Vec<Line<'static>>, Vec<markdown::CodeBlock>) {
    let theme = p.theme;
    let width = p.width;
    match entry.kind {
        EntryKind::User => {
            let mut lines = Vec::new();
            if !entry.attachments.is_empty() {
                let chips = entry
                    .attachments
                    .iter()
                    .enumerate()
                    .map(|(i, a)| Span::styled(fmt::image_chip(i + 1, a.size), theme.chip()))
                    .collect();
                lines.extend(chip_lines(chips, width));
            }
            // An image-only message has no text lines.
            if !entry.text.is_empty() || entry.attachments.is_empty() {
                for text in entry.text.split('\n') {
                    let spans = [Span::styled(text.to_string(), theme.body())];
                    for line in wrap_spans(&spans, width) {
                        lines.push(Line::from(line));
                    }
                }
            }
            (lines, Vec::new())
        }
        EntryKind::Assistant => {
            let streaming = p.streaming == Some(entry.id);
            let rendered = cache.markdown(entry, width, theme);
            let mut body = rendered.lines.clone();
            let mut blocks = rendered.code_blocks.clone();
            if !streaming && let Some(kept) = fold_long(&mut body, entry.id, p) {
                blocks.retain_mut(|b| {
                    if b.header_line >= kept {
                        return false;
                    }
                    b.end_line = b.end_line.min(kept);
                    b.start_line = b.start_line.min(b.end_line);
                    true
                });
            }
            if streaming {
                let cursor = Span::styled("▌", theme.fg(theme.working));
                match body.last_mut() {
                    Some(line) => line.spans.push(cursor),
                    None => body.push(Line::from(cursor)),
                }
            }
            (body, blocks)
        }
        EntryKind::ToolSummary => {
            let spans = [Span::styled(format!("▸ {}", entry.text), theme.dim())];
            let lines = wrap_spans(&spans, width)
                .into_iter()
                .map(Line::from)
                .collect();
            (lines, Vec::new())
        }
        EntryKind::AgentMessage => (agent_message_lines(entry, width, p), Vec::new()),
        EntryKind::Shell => (shell_lines(entry, width, p), Vec::new()),
        EntryKind::Notice | EntryKind::ToAgent => {
            let style = theme.dim().add_modifier(Modifier::ITALIC);
            // Line by line: a question's options stay a list.
            let text = format!("· {}", entry.text);
            let lines = text
                .lines()
                .flat_map(|line| wrap_spans(&[Span::styled(line.to_owned(), style)], width))
                .map(Line::from)
                .collect();
            (lines, Vec::new())
        }
    }
}

/// The shared fold rule: a body longer than [`MAX_ENTRY_LINES`] is cut to [`KEEP_LINES`] plus a
/// dim "show more" line, unless the entry is in `p.expanded` (keyed by entry id) or is the newest
/// reply (`p.newest`). An entry in `p.collapsed` is cut from [`KEEP_LINES`] on, newest or not.
/// Returns `Some(kept)` when truncated so callers can drop or clamp metadata past `kept`.
fn fold_long(body: &mut Vec<Line<'static>>, id: EntryId, p: &Params) -> Option<usize> {
    let forced = p.collapsed.contains(&id);
    let limit = if forced { KEEP_LINES } else { MAX_ENTRY_LINES };
    if body.len() <= limit || p.expanded.contains(&id) || (!forced && p.newest == Some(id)) {
        return None;
    }
    let more = body.len() - KEEP_LINES;
    body.truncate(KEEP_LINES);
    body.push(Line::from(Span::styled(
        format!("… {more} more lines · zo to show"),
        p.theme.dim(),
    )));
    Some(KEEP_LINES)
}

/// A message from another agent: always one dim line until the entry is in `p.expanded`
/// (`zo`), then its whole text in the same dim italic style. `zc` removes it from the set.
fn agent_message_lines(entry: &ConversationEntry, width: usize, p: &Params) -> Vec<Line<'static>> {
    let style = p.theme.dim().add_modifier(Modifier::ITALIC);
    let Some(msg) = entry.agent_message() else {
        return Vec::new();
    };
    let wrap = |text: String| -> Vec<Line<'static>> {
        wrap_spans(&[Span::styled(text, style)], width)
            .into_iter()
            .map(Line::from)
            .collect()
    };
    if !p.expanded.contains(&entry.id) {
        return wrap(if msg.subagent {
            format!("· subagent {} finished · zo to show", msg.from)
        } else {
            format!("· message from {} · zo to show", msg.from)
        });
    }
    msg.body
        .split('\n')
        .flat_map(|text| wrap(text.to_string()))
        .collect()
}

/// Prompt prefix for a local shell entry header (`$ <cmd>`).
const SHELL_PROMPT: &str = "$ ";

/// Renders an [`EntryKind::Shell`] entry: a wrapped `$ <cmd>` header, verbatim code-styled output
/// (folded with [`fold_long`] when long), and a styled status/running/truncation badge when
/// present.
fn shell_lines(entry: &ConversationEntry, width: usize, p: &Params) -> Vec<Line<'static>> {
    let theme = p.theme;
    let (head, rest) = entry
        .text
        .split_once('\n')
        .map_or((entry.text.as_str(), ""), |(h, r)| (h, r));
    let cmd = head.strip_prefix(SHELL_PROMPT).unwrap_or(head);
    let prompt_style = theme.fg(theme.needs_you).add_modifier(Modifier::BOLD);
    let cmd_style = theme.accent();
    let dim = theme.dim();
    let first_room = width.saturating_sub(SHELL_PROMPT.width());
    let cont_room = width.saturating_sub(CODE_CONTINUATION.width());

    let mut lines = Vec::new();
    for (i, part) in wrap_verbatim(cmd, first_room, cont_room)
        .into_iter()
        .enumerate()
    {
        if i == 0 {
            lines.push(Line::from(vec![
                Span::styled(SHELL_PROMPT, prompt_style),
                Span::styled(part.to_string(), cmd_style),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::styled(CODE_CONTINUATION, dim),
                Span::styled(part.to_string(), cmd_style),
            ]));
        }
    }

    if rest.is_empty() {
        return lines;
    }
    if rest == "(running…)" {
        let style = theme.fg(theme.working).add_modifier(Modifier::ITALIC);
        lines.extend(indented_wrap(rest, style, width));
        return lines;
    }
    if rest == "(no output)" {
        let style = dim.add_modifier(Modifier::ITALIC);
        lines.extend(indented_wrap(rest, style, width));
        return lines;
    }

    let (output, badge) = split_shell_badge(rest);
    if !output.is_empty() {
        let mut body: Vec<Line<'static>> =
            markdown::wrap_code_lines(output, width, theme.fg(theme.code), dim)
                .into_iter()
                .map(Line::from)
                .collect();
        fold_long(&mut body, entry.id, p);
        lines.extend(body);
    }
    if let Some(badge) = badge {
        lines.extend(shell_badge_lines(badge, width, theme));
    }
    lines
}

/// Splits a trailing status badge line (`[exit 1]`, `[timed out after 30s]`,
/// `[truncated at 64 KiB]`, `[killed by signal 9]`, `[failed to run: …]`) from shell output.
fn split_shell_badge(rest: &str) -> (&str, Option<&str>) {
    let (body, last) = match rest.rsplit_once('\n') {
        Some((before, after)) => (before, after),
        None => ("", rest),
    };
    let is_badge = last.ends_with(']')
        && (last.starts_with("[exit ")
            || last.starts_with("[timed out ")
            || last.starts_with("[truncated ")
            || last.starts_with("[killed by signal ")
            || last.starts_with("[failed to run: "));
    if is_badge {
        (body, Some(&last[1..last.len() - 1]))
    } else {
        (rest, None)
    }
}

fn indented_wrap(text: &str, style: Style, width: usize) -> Vec<Line<'static>> {
    let room = width.saturating_sub(CODE_INDENT.width()).max(1);
    wrap_spans(&[Span::styled(text.to_string(), style)], room)
        .into_iter()
        .map(|mut row| {
            row.insert(0, Span::raw(CODE_INDENT));
            Line::from(row)
        })
        .collect()
}

fn shell_badge_lines(inner: &str, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let dim = theme.dim();
    let warn = theme.fg(theme.needs_you);
    let err = theme.fg(theme.error).add_modifier(Modifier::BOLD);
    let mut spans = vec![Span::styled("[", dim)];
    for (i, part) in inner.split(" · ").enumerate() {
        if i > 0 {
            spans.push(Span::styled(" · ", dim));
        }
        let style = if part.starts_with("truncated ") {
            warn
        } else {
            err
        };
        spans.push(Span::styled(part.to_string(), style));
    }
    spans.push(Span::styled("]", dim));
    let room = width.saturating_sub(CODE_INDENT.width()).max(1);
    wrap_spans(&spans, room)
        .into_iter()
        .map(|mut row| {
            row.insert(0, Span::raw(CODE_INDENT));
            Line::from(row)
        })
        .collect()
}

/// Older turns recede: every span loses its colour for the dim one but keeps bold and italic.
fn dim(lines: &mut [Line<'static>], theme: &Theme) {
    for line in lines {
        for span in &mut line.spans {
            span.style = Style {
                fg: Some(theme.dim),
                ..span.style
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, kind: EntryKind, text: &str) -> ConversationEntry {
        ConversationEntry {
            id: EntryId(id),
            at_ms: 1_793_528_040_000,
            kind,
            text: text.into(),
            attachments: Vec::new(),
            effort: None,
        }
    }

    fn run(entries: &[ConversationEntry], mutate: impl FnOnce(&mut Params)) -> Transcript {
        let theme = Theme::dusk();
        let folded = HashSet::new();
        let expanded = HashSet::new();
        let mut p = Params {
            width: 60,
            theme: &theme,
            tz: &TimeZone::UTC,
            agent: "coordinator",
            streaming: None,
            folded: &folded,
            expanded: &expanded,
            collapsed: &HashSet::new(),
            newest: None,
        };
        mutate(&mut p);
        build(entries, &p, &mut Cache::default())
    }

    fn texts(t: &Transcript) -> Vec<String> {
        t.lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn labels_blank_rows_and_a_folded_tool_line() {
        let entries = [
            entry(1, EntryKind::User, "What is blocking slice-7?"),
            entry(2, EntryKind::Assistant, "It needs a **key**."),
            entry(3, EntryKind::ToolSummary, "read 2 files · 4 s"),
        ];
        let t = run(&entries, |_| {});
        assert_eq!(
            texts(&t),
            vec![
                "".to_string(),
                rule("── You · 10:14", 60),
                "".into(),
                "What is blocking slice-7?".into(),
                "".into(),
                "".into(),
                rule("── coordinator · 10:14", 60),
                "".into(),
                "It needs a key.".into(),
                "".into(),
                "▸ read 2 files · 4 s".into(),
                "".into(),
            ]
        );
    }

    /// `head` and a rule filling the rest of `width`.
    fn rule(head: &str, width: usize) -> String {
        let fill = width - head.chars().count() - 1;
        format!("{head} {}", "─".repeat(fill))
    }

    #[test]
    fn a_header_rule_spans_the_reading_column() {
        let entries = [entry(1, EntryKind::User, "hi")];
        let t = run(&entries, |p| p.width = 40);
        assert_eq!(t.lines[1].width(), 40);
    }

    #[test]
    fn consecutive_agent_entries_share_one_header() {
        let entries = [
            entry(1, EntryKind::User, "go"),
            entry(2, EntryKind::Assistant, "first chunk"),
            entry(3, EntryKind::ToolSummary, "ran tests"),
            entry(4, EntryKind::Assistant, "second chunk"),
            entry(5, EntryKind::Notice, "turn finished"),
            entry(6, EntryKind::User, "again"),
        ];
        let t = texts(&run(&entries, |_| {}));
        let headers: Vec<&String> = t.iter().filter(|l| l.starts_with("── ")).collect();
        assert_eq!(
            headers,
            vec![
                &rule("── You · 10:14", 60),
                &rule("── coordinator · 10:14", 60),
                &rule("── You · 10:14", 60),
            ]
        );
    }

    #[test]
    fn speakers_get_their_theme_colours_and_the_rule_a_dimmed_one() {
        let theme = Theme::dusk();
        let entries = [
            entry(1, EntryKind::User, "a"),
            entry(2, EntryKind::Assistant, "b"),
        ];
        let t = run(&entries, |_| {});
        let you = &t.lines[1].spans;
        assert_eq!(you[0].style.fg, Some(theme.speaker_you_rule));
        assert_eq!(you[2].style.fg, Some(theme.speaker_you_rule));
        assert_eq!(you[1].style.fg, Some(theme.speaker_you));
        let agent = &t.lines[6].spans;
        assert_eq!(agent[0].style.fg, Some(theme.speaker_agent_rule));
        assert_eq!(agent[1].style.fg, Some(theme.speaker_agent));
        assert!(
            t.lines
                .iter()
                .flat_map(|l| &l.spans)
                .all(|s| s.style.bg.is_none())
        );
    }

    #[test]
    fn a_turn_starts_at_each_user_prompt() {
        let entries = [
            entry(1, EntryKind::User, "a"),
            entry(2, EntryKind::Assistant, "b"),
            entry(3, EntryKind::User, "c"),
            entry(4, EntryKind::Assistant, "d"),
        ];
        let t = run(&entries, |_| {});
        assert_eq!(t.turns.len(), 2);
        assert_eq!(t.turns[0].start_line, 0);
        assert_eq!(t.turns[1].key, EntryId(3));
        assert_eq!(t.turns[1].entries, vec![EntryId(3), EntryId(4)]);
        // A turn starts at the blank row above its first header.
        assert_eq!(texts(&t)[t.turns[1].start_line], "");
        assert_eq!(
            texts(&t)[t.turns[1].start_line + 1],
            rule("── You · 10:14", 60)
        );
    }

    #[test]
    fn entries_before_the_first_prompt_form_a_turn_of_their_own() {
        let entries = [
            entry(1, EntryKind::Assistant, "hello"),
            entry(2, EntryKind::User, "hi"),
        ];
        assert_eq!(run(&entries, |_| {}).turns.len(), 2);
    }

    #[test]
    fn older_turns_are_dimmed_and_the_latest_is_not() {
        let entries = [
            entry(1, EntryKind::User, "old"),
            entry(2, EntryKind::Assistant, "older reply"),
            entry(3, EntryKind::User, "new"),
        ];
        let t = run(&entries, |_| {});
        let theme = Theme::dusk();
        let old_name = &t.lines[1].spans[1];
        assert_eq!(old_name.style.fg, Some(theme.dim));
        let new_name = &t.lines[t.turns[1].start_line + 1].spans[1];
        assert_eq!(new_name.style.fg, Some(theme.speaker_you));
    }

    #[test]
    fn a_folded_turn_keeps_the_prompt_and_hides_the_rest() {
        let entries = [
            entry(1, EntryKind::User, "do it"),
            entry(2, EntryKind::Assistant, "done"),
            entry(3, EntryKind::ToolSummary, "ran tests"),
        ];
        let mut folded = HashSet::new();
        folded.insert(EntryId(1));
        let theme = Theme::dusk();
        let expanded = HashSet::new();
        let p = Params {
            width: 60,
            theme: &theme,
            tz: &TimeZone::UTC,
            agent: "c",
            streaming: None,
            folded: &folded,
            expanded: &expanded,
            collapsed: &HashSet::new(),
            newest: None,
        };
        let t = build(&entries, &p, &mut Cache::default());
        assert_eq!(
            texts(&t),
            vec![
                "".to_string(),
                rule("── You · 10:14", 60),
                "".into(),
                "do it".into(),
                "".into(),
                "▸ 2 entries folded · zo to unfold".into(),
                "".into(),
            ]
        );
    }

    #[test]
    fn the_streaming_reply_shows_a_marker_and_a_cursor() {
        let entries = [entry(1, EntryKind::Assistant, "typing")];
        let t = run(&entries, |p| p.streaming = Some(EntryId(1)));
        let t = texts(&t);
        assert_eq!(t[1], rule("── coordinator · 10:14 ◐", 60));
        assert_eq!(t[3], "typing▌");
    }

    #[test]
    fn a_long_reply_is_cut_with_a_show_more_line_unless_expanded() {
        let long = (0..100)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let entries = [entry(1, EntryKind::Assistant, &long)];
        let cut = texts(&run(&entries, |_| {}));
        assert!(cut.iter().any(|l| l.contains("more lines · zo to show")));
        assert!(!cut.iter().any(|l| l == "line 99"));
        let theme = Theme::dusk();
        let folded = HashSet::new();
        let mut expanded = HashSet::new();
        expanded.insert(EntryId(1));
        let p = Params {
            width: 60,
            theme: &theme,
            tz: &TimeZone::UTC,
            agent: "c",
            streaming: None,
            folded: &folded,
            expanded: &expanded,
            collapsed: &HashSet::new(),
            newest: None,
        };
        let full = texts(&build(&entries, &p, &mut Cache::default()));
        assert!(full.iter().any(|l| l == "line 99"));
    }

    #[test]
    fn an_agent_message_is_one_line_until_expanded() {
        let report = (0..100)
            .map(|i| format!("finding {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let entries = [entry(
            1,
            EntryKind::AgentMessage,
            &dovetail_api::agents::conversation::agent_message_text("scout", true, &report),
        )];
        let folded = texts(&run(&entries, |_| {}));
        assert_eq!(folded[3], "· subagent scout finished · zo to show");
        assert!(!folded.iter().any(|l| l.contains("finding")));
        let theme = Theme::dusk();
        let none = HashSet::new();
        let expanded = HashSet::from([EntryId(1)]);
        let p = Params {
            width: 60,
            theme: &theme,
            tz: &TimeZone::UTC,
            agent: "coordinator",
            streaming: None,
            folded: &none,
            expanded: &expanded,
            collapsed: &HashSet::new(),
            newest: None,
        };
        let full = texts(&build(&entries, &p, &mut Cache::default()));
        assert_eq!(full[3], "finding 0");
        assert!(full.iter().any(|l| l == "finding 99"));
    }

    #[test]
    fn a_message_from_a_peer_names_the_sender() {
        let text =
            dovetail_api::agents::conversation::agent_message_text("slice-7", false, "hello");
        let entries = [entry(1, EntryKind::AgentMessage, &text)];
        let t = texts(&run(&entries, |_| {}));
        assert_eq!(t[3], "· message from slice-7 · zo to show");
    }

    #[test]
    fn user_text_keeps_its_line_breaks_and_wraps() {
        let entries = [entry(
            1,
            EntryKind::User,
            "first\nsecond line that is rather long indeed and wraps around",
        )];
        let t = texts(&run(&entries, |p| p.width = 20));
        assert_eq!(t[3], "first");
        assert!(t.len() > 4);
    }

    #[test]
    fn the_cache_drops_entries_the_conversation_no_longer_holds() {
        let theme = Theme::dusk();
        let folded = HashSet::new();
        let expanded = HashSet::new();
        let p = Params {
            width: 60,
            theme: &theme,
            tz: &TimeZone::UTC,
            agent: "coordinator",
            streaming: None,
            folded: &folded,
            expanded: &expanded,
            collapsed: &HashSet::new(),
            newest: None,
        };
        let mut cache = Cache::default();
        let entries: Vec<_> = (1..=10)
            .map(|i| entry(i, EntryKind::Assistant, "text"))
            .collect();
        build(&entries, &p, &mut cache);
        assert_eq!(cache.len(), 10);
        build(&entries[6..], &p, &mut cache);
        assert_eq!(cache.len(), 4);
    }

    #[test]
    fn the_cache_reparses_only_when_text_or_width_changes() {
        let theme = Theme::dusk();
        let mut cache = Cache::default();
        let mut e = entry(1, EntryKind::Assistant, "one");
        assert_eq!(cache.markdown(&e, 40, &theme).lines.len(), 1);
        e.text.push_str("\n\ntwo");
        assert_eq!(cache.markdown(&e, 40, &theme).lines.len(), 3);
    }

    #[test]
    fn code_blocks_are_offset_into_transcript_lines_and_dropped_or_clamped_when_folded() {
        let entries = [
            entry(1, EntryKind::User, "first"),
            entry(2, EntryKind::Assistant, "```rust\nlet a = 1;\n```"),
            entry(3, EntryKind::User, "second"),
            entry(4, EntryKind::Assistant, "```sh\necho hi\n```"),
        ];
        let full = run(&entries, |_| {});
        let rendered = texts(&full);
        assert_eq!(full.code_blocks.len(), 2);
        assert_eq!(full.code_blocks[0].entry, EntryId(2));
        assert_eq!(full.code_blocks[0].raw, "let a = 1;");
        assert_eq!(rendered[full.code_blocks[0].header_line], "rust  [copy]");
        assert_eq!(rendered[full.code_blocks[0].start_line], "  let a = 1;");
        assert_eq!(full.code_blocks[1].entry, EntryId(4));
        assert_eq!(full.code_blocks[1].raw, "echo hi");
        assert_eq!(rendered[full.code_blocks[1].header_line], "sh  [copy]");
        assert_eq!(rendered[full.code_blocks[1].start_line], "  echo hi");

        // Folding the first turn drops its code block and keeps the second turn's block aligned.
        let theme = Theme::dusk();
        let folded = HashSet::from([EntryId(1)]);
        let expanded = HashSet::new();
        let collapsed = HashSet::new();
        let with_fold = build(
            &entries,
            &Params {
                width: 60,
                theme: &theme,
                tz: &TimeZone::UTC,
                agent: "coordinator",
                streaming: None,
                folded: &folded,
                expanded: &expanded,
                collapsed: &collapsed,
                newest: None,
            },
            &mut Cache::default(),
        );
        let folded_lines = texts(&with_fold);
        assert_eq!(with_fold.code_blocks.len(), 1);
        assert_eq!(with_fold.code_blocks[0].entry, EntryId(4));
        assert_eq!(
            folded_lines[with_fold.code_blocks[0].header_line],
            "sh  [copy]"
        );

        // `fold_long` clamps a block straddling KEEP_LINES and drops blocks after KEEP_LINES.
        let before: String = (0..18)
            .map(|i| format!("para {i}"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let straddle: String = (0..25)
            .map(|i| format!("let line_{i} = {i};"))
            .collect::<Vec<_>>()
            .join("\n");
        let md = format!("{before}\n\n```rust\n{straddle}\n```\n\n```sh\nhidden_cmd\n```");
        let long_entries = [entry(10, EntryKind::Assistant, &md)];
        let cut = run(&long_entries, |_| {});
        assert_eq!(
            cut.code_blocks.len(),
            1,
            "second block past KEEP_LINES should be dropped: {:?}",
            cut.code_blocks
        );
        let b = &cut.code_blocks[0];
        assert_eq!(b.raw, straddle, "raw stays full even when clamped");
        // Body starts at transcript line 3 (blank, header, blank), so KEEP_LINES ends at 3 + KEEP_LINES.
        assert_eq!(b.end_line, 3 + KEEP_LINES);
        assert_eq!(texts(&cut)[b.header_line], "rust  [copy]");
    }

    #[test]
    fn code_blocks_and_tool_summaries_never_exceed_column_width() {
        let entries = [
            entry(
                1,
                EntryKind::Assistant,
                "```bash\nFS_EVAL_VIRTUAL_KEY=dev cargo test -p dovetail-tui --no-fail-fast -- --nocapture\n```",
            ),
            entry(
                2,
                EntryKind::ToolSummary,
                "Bash ×3 · Read ×4 · Edit ×2 · Grep ×5 · mcp_tool_with_a_long_name",
            ),
        ];
        let t = run(&entries, |p| p.width = 32);
        let rendered = texts(&t);
        assert!(
            t.lines.iter().all(|l| l.width() <= 32),
            "every transcript line must fit within width: {rendered:?}"
        );
        assert!(
            rendered.iter().any(|l| l.starts_with("  ↳ ")),
            "long command in code block should wrap with continuation mark: {rendered:?}"
        );
    }

    #[test]
    fn shell_entry_renders_header_states_badges_and_folds_long_output() {
        let theme = Theme::dusk();
        // Shell entry after an assistant reply keeps the turn bright and gets its own Shell header.
        let entries = [
            entry(1, EntryKind::User, "check status"),
            entry(2, EntryKind::Assistant, "sure"),
            entry(3, EntryKind::Shell, "$ git status\nOn branch main"),
        ];
        let t = run(&entries, |_| {});
        let rendered = texts(&t);
        assert!(
            rendered.iter().any(|l| l.starts_with("── Shell · 10:14 ")),
            "shell entry should render under its own Shell speaker header: {rendered:?}"
        );
        assert!(
            rendered.iter().any(|l| l == "$ git status"),
            "command line should render with $ prefix: {rendered:?}"
        );
        assert!(
            rendered.iter().any(|l| l == "  On branch main"),
            "shell output should render with code indent: {rendered:?}"
        );
        // Shell entry does not start a new turn, so the preceding turn is not dimmed.
        assert_eq!(t.turns.len(), 1);
        assert_eq!(t.lines[1].spans[1].style.fg, Some(theme.speaker_you));

        // Running and no-output placeholders render with their distinct italic styles.
        let running = run(
            &[entry(1, EntryKind::Shell, "$ sleep 5\n(running…)")],
            |_| {},
        );
        let run_line = running
            .lines
            .iter()
            .find(|l| l.spans.iter().any(|s| s.content.contains("(running…)")))
            .expect("running line");
        let run_span = run_line
            .spans
            .iter()
            .find(|s| s.content.contains("(running…)"))
            .unwrap();
        assert_eq!(run_span.style.fg, Some(theme.working));
        assert!(run_span.style.add_modifier.contains(Modifier::ITALIC));

        let empty = run(&[entry(1, EntryKind::Shell, "$ true\n(no output)")], |_| {});
        let empty_line = empty
            .lines
            .iter()
            .find(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
                    .contains("(no output)")
            })
            .expect("no output line");
        let empty_span = empty_line
            .spans
            .iter()
            .find(|s| s.content.contains("output"))
            .unwrap();
        assert_eq!(empty_span.style.fg, Some(theme.dim));
        assert!(empty_span.style.add_modifier.contains(Modifier::ITALIC));

        // Combined error + truncation badge styles exit in error and truncated in needs_you.
        let badged = run(
            &[entry(
                1,
                EntryKind::Shell,
                "$ noisy\nout\n[exit 2 · truncated at 64 KiB]",
            )],
            |_| {},
        );
        let badge_line = badged
            .lines
            .iter()
            .find(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
                    .contains("exit 2")
            })
            .expect("badge line");
        let exit_span = badge_line
            .spans
            .iter()
            .find(|s| s.content.contains("exit"))
            .unwrap();
        let trunc_span = badge_line
            .spans
            .iter()
            .find(|s| s.content.contains("truncated"))
            .unwrap();
        assert_eq!(exit_span.style.fg, Some(theme.error));
        assert_eq!(trunc_span.style.fg, Some(theme.needs_you));

        // Long output wraps within width and folds with fold_long unless expanded.
        let long_body = (0..80)
            .map(|i| format!("row-{i}-with-extra-width-to-test-wrapping"))
            .collect::<Vec<_>>()
            .join("\n");
        let long = run(
            &[entry(
                1,
                EntryKind::Shell,
                &format!("$ seq 80\n{long_body}"),
            )],
            |p| p.width = 32,
        );
        let long_texts = texts(&long);
        assert!(
            long.lines.iter().all(|l| l.width() <= 32),
            "every shell line must fit within width: {long_texts:?}"
        );
        assert!(
            long_texts.iter().any(|l| l.starts_with("  ↳ ")),
            "long shell output should wrap with continuation mark"
        );
        assert!(
            long_texts
                .iter()
                .any(|l| l.contains("more lines · zo to show")),
            "long shell output should fold: {long_texts:?}"
        );
    }
}
