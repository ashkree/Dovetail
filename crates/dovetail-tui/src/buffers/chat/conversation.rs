//! One agent's conversation: the reading column, scrolling, folding turns and the chat input.
//! The text itself is built by `render::transcript`.

use std::collections::{HashMap, HashSet};

use crossterm::event::KeyEvent;
use dovetail_api::{
    Command,
    agents::agent::{AgentId, AgentStatus},
    agents::conversation::{Attachment, ConversationCommand, EntryId, EntryKind, MAX_ATTACHMENTS},
    app::{AppCommand, Paste},
};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::super::{Buffer, Effect, ViewCx, pane, title};
use crate::fmt;
use crate::input::chat::{self, ChatInput, ChatKeyOutcome};
use crate::keymap::action::Action;
use crate::layout::region::BufferKind;
use crate::render::markdown;
use crate::render::reading_column::{self, DEFAULT_WIDTH};
use crate::render::transcript::{self, TranscriptCodeBlock, Turn};
use crate::theme::Theme;

/// The bar in the margin beside the entry under the cursor.
const CURSOR_BAR: &str = "▎";

/// Per-agent view state, so switching agents keeps each one's place.
struct AgentView {
    /// First visible line.
    top: usize,
    /// Stuck to the bottom: new text scrolls into view.
    follow: bool,
    folded: HashSet<EntryId>,
    expanded: HashSet<EntryId>,
    /// Entries cut by `zc`, even the newest reply.
    collapsed: HashSet<EntryId>,
    /// The entry `zc`/`zo` last acted on, kept as the cursor until the next movement key, so
    /// the entry stays selected while it shrinks or grows. Otherwise the cursor is the entry
    /// at the middle of the view.
    pinned: Option<EntryId>,
    cache: transcript::Cache,
    draft: String,
    /// Where the cursor was in the draft when the chat bar was left.
    draft_cursor: usize,
    /// Images attached to the unsent draft.
    draft_images: Vec<Attachment>,
    /// The oldest entry when older history was last asked for, to ask once.
    loading: Option<EntryId>,
    /// Oldest entry and line count at the last draw, to keep the view in place when older
    /// history arrives above it.
    drawn: Option<(EntryId, usize)>,
    /// Index into `Layout::code_blocks` of the selected code block, cleared on manual scroll
    /// or agent switch.
    selected_block: Option<usize>,
}

impl Default for AgentView {
    /// A new view follows the bottom, like a chat.
    fn default() -> Self {
        Self {
            top: 0,
            follow: true,
            folded: HashSet::new(),
            expanded: HashSet::new(),
            collapsed: HashSet::new(),
            pinned: None,
            cache: transcript::Cache::default(),
            draft: String::new(),
            draft_cursor: 0,
            draft_images: Vec::new(),
            loading: None,
            drawn: None,
            selected_block: None,
        }
    }
}

/// What the last draw learned about the text, for the keys that follow it.
#[derive(Default)]
struct Layout {
    /// The lines of the last draw, for search.
    lines: Vec<Line<'static>>,
    turns: Vec<Turn>,
    /// Code blocks in the last draw, with line indices shifted for any top banner.
    code_blocks: Vec<TranscriptCodeBlock>,
    /// The entry under the cursor.
    cursor: Option<EntryId>,
    max_top: usize,
    /// Rows of text in view, for paging.
    page: usize,
    /// Older history exists; its oldest known entry.
    older: Option<EntryId>,
}

/// The conversation buffer.
pub struct ConversationBuffer {
    agent: Option<AgentId>,
    previous: Option<AgentId>,
    views: HashMap<AgentId, AgentView>,
    chat: Option<ChatInput>,
    reading_width: u16,
    layout: Layout,
    /// [`BufferKind::Conversation`] in the main region, [`BufferKind::SidePanel`] inside the
    /// side panel.
    kind: BufferKind,
    /// Added to the pane title (the side panel's "2/3 ⇥").
    heading_suffix: Option<String>,
    /// The last draw put a spinner on screen (the working line).
    shows_working: bool,
}

impl Default for ConversationBuffer {
    fn default() -> Self {
        Self {
            agent: None,
            previous: None,
            views: HashMap::new(),
            chat: None,
            reading_width: DEFAULT_WIDTH,
            layout: Layout::default(),
            kind: BufferKind::Conversation,
            heading_suffix: None,
            shows_working: false,
        }
    }
}

impl ConversationBuffer {
    /// Whether the last draw put a spinner on screen, so the UI must keep animating.
    pub fn shows_working(&self) -> bool {
        self.shows_working
    }

    /// Forgets the spinner; the next draw says again.
    pub fn clear_working(&mut self) {
        self.shows_working = false;
    }

    /// The conversation view of the side panel.
    pub fn for_panel() -> Self {
        Self {
            kind: BufferKind::SidePanel,
            ..Self::default()
        }
    }

    /// The conversation view of reading mode's Ask column: its answers' citation markers are
    /// coloured as in the reading column.
    pub fn for_ask() -> Self {
        Self {
            kind: BufferKind::Ask,
            ..Self::default()
        }
    }

    /// How tall the chat bar is for an area `width` wide: its border and the rows the text wraps
    /// to, at most `max`.
    pub fn bar_height(&mut self, width: u16, max: u16) -> u16 {
        let pad = crate::theme::CHAT_PADDING.x;
        // Border and the pane's own padding column on each side, then the chat padding.
        let chat_width = width.saturating_sub(4 + 2 * pad);
        let text_width = usize::from(chat_width.saturating_sub(2));
        let input_rows = self.chat.as_mut().map_or(1, |c| {
            c.set_wrap_width(text_width);
            c.visual_rows(text_width)
        });
        (2 + input_rows as u16).min(max)
    }

    /// Draws the chat bar pane for `name` into `area` (sized by [`bar_height`](Self::bar_height)):
    /// the input while it is open, else a hint or the draft left behind. `typing` puts the pane
    /// in the focus colour.
    pub fn render_bar(
        &self,
        frame: &mut Frame,
        area: Rect,
        typing: bool,
        name: &str,
        theme: &Theme,
    ) {
        let pad = crate::theme::CHAT_PADDING.x;
        let chat_title = if self.chat.is_some() {
            format!("chat › {name} · ⏎ send · ^k read")
        } else {
            format!("chat › {name}")
        };
        let chat_inner = pane(
            frame,
            area,
            title(&chat_title, typing, theme),
            typing,
            theme,
        );
        let input_area = Rect {
            x: chat_inner.x + pad.min(chat_inner.width / 2),
            width: chat_inner.width.saturating_sub(2 * pad),
            ..chat_inner
        };
        if let Some(chat) = &self.chat {
            chat.render(frame, input_area, theme);
        } else if input_area.height > 0 {
            let hint = Rect {
                height: 1,
                ..input_area
            };
            // A draft left with Ctrl-k or Esc stays in view, so it is clear what `i` goes back to.
            let draft = self
                .agent
                .as_ref()
                .and_then(|a| self.views.get(a))
                .map(|v| v.draft.lines().next().unwrap_or("").trim())
                .unwrap_or("");
            let text = if draft.is_empty() && self.kind == BufferKind::Ask {
                "› i to ask · ]s [s cite · gd open · dd close".to_string()
            } else if draft.is_empty() && self.kind == BufferKind::SidePanel {
                "› i or ^j to type · ⇥ next chat · dd close · ␣? hide".to_string()
            } else if draft.is_empty() && self.kind == BufferKind::Home {
                "› i to type · ⇥ projects · ]] [[ turns".to_string()
            } else if draft.is_empty() {
                "› i or ^j to type · ]] [[ turns · zc zo fold entry · zC zO turn".to_string()
            } else {
                format!("› {draft} · i or ^j to go on typing")
            };
            let text = fmt::truncate(&text, usize::from(hint.width));
            frame.render_widget(Paragraph::new(Span::styled(text, theme.dim())), hint);
        }
    }

    /// The conversation view of the Home greeter.
    pub fn for_home() -> Self {
        Self {
            kind: BufferKind::Home,
            ..Self::default()
        }
    }

    /// Text added to the pane title, after the agent's.
    pub fn set_heading_suffix(&mut self, suffix: Option<String>) {
        self.heading_suffix = suffix;
    }

    /// Shows no agent (the side panel when its last side chat closes).
    pub fn clear(&mut self) {
        self.park_chat();
        if let Some(prev) = self.agent.as_ref().and_then(|id| self.views.get_mut(id)) {
            prev.selected_block = None;
        }
        self.previous = self.agent.take();
        self.layout = Layout::default();
    }

    /// The agent shown.
    pub fn agent(&self) -> Option<&AgentId> {
        self.agent.as_ref()
    }

    /// The agent shown before this one, for the alternate-agent key.
    pub fn previous(&self) -> Option<&AgentId> {
        self.previous.as_ref()
    }

    /// Shows another agent, remembering the one it replaces.
    pub fn show(&mut self, agent: AgentId) {
        if self.agent.as_ref() != Some(&agent) {
            if let Some(prev) = self.agent.as_ref().and_then(|id| self.views.get_mut(id)) {
                prev.selected_block = None;
            }
            if let Some(next) = self.views.get_mut(&agent) {
                next.selected_block = None;
            }
            self.previous = self.agent.replace(agent);
            self.layout = Layout::default();
        }
    }

    /// Starts typing to `agent`, picking up its unsent draft.
    pub fn begin_chat(&mut self, agent: AgentId) {
        self.show(agent.clone());
        let view = self.views.entry(agent).or_default();
        self.chat = Some(ChatInput::open(
            &view.draft,
            view.draft_cursor,
            view.draft_images.clone(),
        ));
    }

    /// Puts `text` back in `agent`'s chat bar, cursor at its end (a refused slash command). The
    /// images come back as chips ahead of the text, since `take_markers` took theirs out.
    pub fn keep_draft(&mut self, agent: AgentId, text: &str, images: Vec<Attachment>) {
        let view = self.views.entry(agent.clone()).or_default();
        let chips: String = images
            .iter()
            .enumerate()
            .map(|(i, a)| format!("{} ", chat::marker(i, a)))
            .collect();
        view.draft = format!("{chips}{text}");
        view.draft_cursor = view.draft.len();
        view.draft_images = images;
        self.begin_chat(agent);
    }

    /// How many images the message being typed carries: those whose marker is still in the text.
    pub fn attachment_count(&self) -> usize {
        self.chat.as_ref().map_or(0, ChatInput::attachment_count)
    }

    /// Puts the core's answer to a Ctrl-V into `agent`'s message: at the cursor while its chat
    /// bar is open, else at the end of its draft (the user may have pressed Esc while the
    /// clipboard was read). Returns a notice for the status bar, if any.
    pub fn receive_paste(&mut self, agent: &AgentId, paste: Paste) -> Option<String> {
        let live = self.chat.is_some() && self.agent.as_ref() == Some(agent);
        match paste {
            Paste::Refused(notice) => Some(notice),
            Paste::Text(text) if live => {
                if let Some(chat) = self.chat.as_mut() {
                    chat.paste_text(&text);
                }
                None
            }
            Paste::Text(text) => {
                self.views
                    .entry(agent.clone())
                    .or_default()
                    .draft
                    .push_str(&text);
                None
            }
            Paste::Image(image) if live => self.chat.as_mut().and_then(|c| c.paste_image(image)),
            Paste::Image(image) => {
                let view = self.views.entry(agent.clone()).or_default();
                let present = chat::count_present_markers(&view.draft, &view.draft_images);
                if present >= MAX_ATTACHMENTS {
                    return Some(format!("at most {MAX_ATTACHMENTS} images per message"));
                }
                let tag = format!("{} ", chat::marker(view.draft_images.len(), &image));
                view.draft_images.push(image);
                view.draft.push_str(&tag);
                None
            }
        }
    }

    /// Whether the chat input is open.
    pub fn is_chatting(&self) -> bool {
        self.chat.is_some()
    }

    /// Deletes a whole image marker when the cursor sits right after one (and the space pasted
    /// with it) ([`Action::DropLastAttachment`]). Returns whether one was deleted.
    pub fn drop_last_attachment(&mut self) -> bool {
        self.chat
            .as_mut()
            .is_some_and(ChatInput::drop_last_attachment)
    }

    /// Applies a key to the chat input. `Enter` returns the prompt and its images to send;
    /// `Esc` keeps both as the agent's draft. While the `@` popup is open it takes its
    /// keys first. A `/` typed as the first character asks for the command picker
    /// ([`take_command_request`](Self::take_command_request)).
    pub fn chat_key(&mut self, key: KeyEvent) -> Option<(AgentId, String, Vec<Attachment>)> {
        let agent = self.agent.clone()?;
        let outcome = self.chat.as_mut()?.key(key);
        match outcome {
            ChatKeyOutcome::Submit(text, images) => {
                self.chat = None;
                let view = self.views.entry(agent.clone()).or_default();
                if text.is_empty() && images.is_empty() {
                    return None;
                }
                view.draft.clear();
                view.draft_images.clear();
                view.follow = true;
                Some((agent, text, images))
            }
            ChatKeyOutcome::Cancel => {
                self.park_chat();
                None
            }
            ChatKeyOutcome::Pending => None,
        }
    }

    /// Whether the last key typed a `/` into an empty chat bar: the app opens the command picker.
    pub fn take_command_request(&mut self) -> bool {
        self.chat
            .as_mut()
            .is_some_and(ChatInput::take_command_request)
    }

    /// The `/` picker handed over on a space: the bar becomes `/` plus what was typed in the
    /// picker plus the space, cursor at the end, as if it had been typed in the bar.
    pub fn continue_slash(&mut self, typed: &str) {
        if let Some(chat) = self.chat.as_mut() {
            chat.continue_slash(typed);
        }
    }

    /// Puts a picked command into the chat bar as `/name `. A lone `/` (what opened the picker)
    /// becomes the command; otherwise it goes in at the cursor.
    pub fn insert_command(&mut self, name: &str) {
        if let Some(chat) = self.chat.as_mut() {
            chat.insert_command(name);
        }
    }

    /// A path listing the `@` popup is waiting for: the agent and directory to ask about.
    pub fn take_path_request(&mut self) -> Option<(AgentId, Option<String>)> {
        let dir = self.chat.as_mut()?.take_path_request()?;
        Some((self.agent.clone()?, dir))
    }

    /// Takes a path listing from the core, if it is for the chat bar now open.
    pub fn receive_paths(&mut self, agent: &AgentId, dir: Option<String>, paths: Vec<String>) {
        if self.agent.as_ref() != Some(agent) {
            return;
        }
        if let Some(chat) = self.chat.as_mut() {
            chat.receive_paths(dir, paths);
        }
    }

    /// Closes the chat input, keeping its text, cursor and images as the agent's draft.
    pub fn park_chat(&mut self) {
        let (Some(chat), Some(agent)) = (self.chat.take(), self.agent.clone()) else {
            return;
        };
        let (draft, cursor, images) = chat.into_draft();
        let view = self.views.entry(agent).or_default();
        view.draft = draft;
        view.draft_cursor = cursor;
        view.draft_images = images;
    }

    fn view(&mut self) -> Option<&mut AgentView> {
        let agent = self.agent.clone()?;
        Some(self.views.entry(agent).or_default())
    }

    /// Asks for older history once, when the view is at the top and the tail says there is more.
    fn maybe_load_older(&mut self, effects: &mut Vec<Effect>) {
        let (Some(agent), Some(oldest)) = (self.agent.clone(), self.layout.older) else {
            return;
        };
        if let Some(view) = self.view()
            && view.top == 0
            && view.loading != Some(oldest)
        {
            view.loading = Some(oldest);
            effects.push(Effect::Command(Command::Conversation(
                ConversationCommand::Load {
                    agent,
                    before: Some(oldest),
                },
            )));
        }
    }

    fn scroll_to(&mut self, top: usize) {
        let max_top = self.layout.max_top;
        if let Some(view) = self.view() {
            view.top = top.min(max_top);
            view.follow = top >= max_top;
        }
    }

    /// The turn that holds `entry`.
    fn turn_of(&self, entry: EntryId) -> Option<&Turn> {
        self.layout
            .turns
            .iter()
            .find(|t| t.entries.contains(&entry))
    }

    /// Steps through `self.layout.code_blocks` and scrolls so the selected block is in view.
    fn select_code_block(&mut self, forward: bool, top: usize, effects: &mut Vec<Effect>) {
        let total = self.layout.code_blocks.len();
        if total == 0 {
            effects.push(Effect::Note("no code blocks in this conversation".into()));
            return;
        }
        let page = self.layout.page.max(1);
        let current = self
            .agent
            .as_ref()
            .and_then(|a| self.views.get(a))
            .and_then(|v| v.selected_block)
            .filter(|&i| i < total);
        let next = match current {
            Some(i) if forward => (i + 1) % total,
            Some(i) => (i + total - 1) % total,
            None if forward => self
                .layout
                .code_blocks
                .iter()
                .position(|b| b.header_line >= top)
                .unwrap_or(0),
            None => self
                .layout
                .code_blocks
                .iter()
                .rposition(|b| b.header_line < top + page)
                .unwrap_or(total - 1),
        };
        let (first, last, lang) = {
            let block = &self.layout.code_blocks[next];
            let first = block.header_line;
            let last = block.end_line.saturating_sub(1).max(first);
            (first, last, block.lang.clone())
        };
        let new_top = super::super::scroll_to(top, first, last, page);
        self.scroll_to(new_top);
        if let Some(view) = self.view() {
            view.selected_block = Some(next);
            view.pinned = None;
        }
        let note = match lang {
            Some(lang) => format!("code block {}/{total} ({lang}) · y to copy", next + 1),
            None => format!("code block {}/{total} · y to copy", next + 1),
        };
        effects.push(Effect::Note(note));
    }

    /// Copies the selected code block, or the last one visible in the viewport, or the last in
    /// the transcript.
    fn copy_code_block(&mut self, top: usize, effects: &mut Vec<Effect>) {
        let blocks = &self.layout.code_blocks;
        if blocks.is_empty() {
            effects.push(Effect::Note("no code blocks to copy".into()));
            return;
        }
        let selected = self
            .agent
            .as_ref()
            .and_then(|a| self.views.get(a))
            .and_then(|v| v.selected_block)
            .and_then(|i| blocks.get(i));
        let block = selected
            .or_else(|| {
                let bottom = top + self.layout.page.max(1);
                blocks.iter().rfind(|b| {
                    let block_end = b.end_line.max(b.header_line + 1);
                    block_end > top && b.header_line < bottom
                })
            })
            .or_else(|| blocks.last());
        let Some(block) = block else {
            effects.push(Effect::Note("no code blocks to copy".into()));
            return;
        };
        let text = block.raw.clone();
        let count = if text.is_empty() {
            0
        } else {
            text.split('\n').count()
        };
        let noun = if count == 1 { "line" } else { "lines" };
        effects.push(Effect::Command(Command::App(AppCommand::Copy { text })));
        effects.push(Effect::Note(format!("copied {count} {noun}")));
    }
}

/// Highlights the `[copy]` badge on a selected code block's header line.
fn highlight_copy_badge(line: &Line<'static>, theme: &Theme) -> Line<'static> {
    let badge_style = theme.accent().patch(theme.selected());
    let spans: Vec<Span<'static>> = line
        .spans
        .iter()
        .map(|s| {
            if s.content.as_ref() == markdown::COPY_BADGE {
                Span::styled(s.content.clone(), badge_style)
            } else {
                s.clone()
            }
        })
        .collect();
    Line::from(spans)
}

impl Buffer for ConversationBuffer {
    fn kind(&self) -> BufferKind {
        self.kind
    }

    fn render(&mut self, cx: &ViewCx, frame: &mut Frame, area: Rect, focused: bool) {
        let theme = cx.theme;
        let agent = self
            .agent
            .as_ref()
            .and_then(|id| cx.snap.agents.iter().find(|a| &a.id == id));
        let heading = match agent {
            Some(a) => {
                let mut parts = vec![a.name.clone()];
                parts.extend(self.heading_suffix.clone());
                parts.join(" · ")
            }
            None => "no agent".into(),
        };
        // The chat bar is a pane of its own under the conversation, like the inbox and the
        // tree: bordered, titled, and the one in the focus colour while you type (ADR 0010).
        let chatting = self.chat.is_some();
        let chat_height = self.bar_height(area.width, area.height / 2);
        let conversation_area = Rect {
            height: area.height - chat_height,
            ..area
        };
        let chat_area = Rect {
            y: area.y + conversation_area.height,
            height: chat_height,
            ..area
        };

        let reading = focused && !chatting;
        let inner = pane(
            frame,
            conversation_area,
            title(&heading, reading, theme),
            reading,
            theme,
        );
        let body = crate::theme::CHAT_PADDING.shrink(inner);
        // The bottom row is the working line's: always reserved, so it never shifts the text.
        let reserve = u16::from(body.height >= 3);
        let working_row = Rect {
            y: body.y + body.height - reserve,
            height: reserve,
            ..body
        };
        let body = Rect {
            height: body.height - reserve,
            ..body
        };

        let name = agent.map_or("no agent", |a| a.name.as_str());
        self.render_bar(frame, chat_area, focused && chatting, name, theme);

        let Some(agent) = agent else { return };
        let column = reading_column::column(body, self.reading_width);
        let tail = cx.snap.conversations.get(&agent.id);
        let entries = tail.map_or(&[][..], |t| t.entries.as_slice());
        let streaming = (agent.status == AgentStatus::Working)
            .then(|| entries.last())
            .flatten()
            .filter(|e| e.kind == EntryKind::Assistant)
            .map(|e| e.id);
        let agent_id = agent.id.clone();
        let name = agent.name.clone();
        let older = tail
            .filter(|t| t.has_more)
            .and_then(|t| t.entries.first().map(|e| e.id));
        // Views of agents that are gone (archived, removed) go with them.
        self.views
            .retain(|id, _| *id == agent_id || cx.snap.agents.iter().any(|a| a.id == *id));
        let view = self.views.entry(agent_id).or_default();
        let params = transcript::Params {
            width: usize::from(column.width),
            theme,
            tz: cx.tz,
            agent: &name,
            streaming,
            folded: &view.folded,
            expanded: &view.expanded,
            collapsed: &view.collapsed,
            newest: transcript::newest_reply(entries),
        };
        let mut built = transcript::build(entries, &params, &mut view.cache);
        if self.kind == BufferKind::Ask {
            built.lines = crate::render::citations::colour(built.lines, theme);
        }
        if older.is_some() {
            let note = Line::from(Span::styled(
                "↑ older history · k or gg at the top loads it",
                theme.dim(),
            ));
            // The transcript already opens with a blank row before its first header.
            built.lines.insert(0, note);
            for turn in &mut built.turns {
                turn.start_line += 1;
            }
            for block in &mut built.code_blocks {
                block.header_line += 1;
                block.start_line += 1;
                block.end_line += 1;
            }
        }

        // Older history landed above the view: move down by what it added so the lines being
        // read stay put.
        let oldest = entries.first().map(|e| e.id);
        if let (Some((was, lines)), Some(now)) = (view.drawn, oldest)
            && was != now
            && entries.iter().any(|e| e.id == was)
            && !view.follow
        {
            let grown = built.lines.len() as isize - lines as isize;
            view.top = view.top.saturating_add_signed(grown);
            view.selected_block = None;
        }
        view.drawn = oldest.map(|id| (id, built.lines.len()));
        if view
            .selected_block
            .is_some_and(|i| i >= built.code_blocks.len())
        {
            view.selected_block = None;
        }
        let selected_header = view
            .selected_block
            .and_then(|i| built.code_blocks.get(i))
            .map(|b| b.header_line);

        let height = usize::from(body.height);
        let max_top = built.lines.len().saturating_sub(height);
        if view.follow || view.top > max_top {
            view.top = max_top;
        }
        let top = view.top;
        // The cursor: the entry a `zc`/`zo` just acted on, else the one at the middle of the view.
        let cursor = view
            .pinned
            .filter(|id| built.spans.iter().any(|s| s.id == *id))
            .or_else(|| transcript::entry_at(&built.spans, top + height / 2));
        let span = cursor.and_then(|id| built.spans.iter().find(|s| s.id == id));
        for (row, line) in built.lines.iter().skip(top).take(height).enumerate() {
            let rect = Rect {
                x: column.x,
                y: body.y + row as u16,
                width: body.x + body.width - column.x,
                height: 1,
            };
            let at = top + row;
            let rendered = if selected_header == Some(at) {
                highlight_copy_badge(line, theme)
            } else {
                line.clone()
            };
            frame.render_widget(Paragraph::new(rendered), rect);
            // A bar in the padding left of the column marks the entry under the cursor, on
            // its text rows only (blank rows would make a bar the eye cannot attach to).
            if reading
                && column.x > inner.x
                && span.is_some_and(|s| at >= s.start && at < s.end)
                && !line.spans.iter().all(|s| s.content.trim().is_empty())
            {
                let gutter = Rect {
                    x: column.x - 1,
                    width: 1,
                    ..rect
                };
                frame.render_widget(
                    Paragraph::new(Span::styled(CURSOR_BAR, theme.accent())),
                    gutter,
                );
            }
        }
        if working_row.height > 0
            && let Some(since) = cx.activity.working_for(&agent.id, cx.now_ms)
        {
            self.shows_working = true;
            let width = usize::from(body.x + body.width - column.x);
            let line = crate::render::working::working_line(
                theme, agent, entries, since, cx.now_ms, width,
            );
            let rect = Rect {
                x: column.x,
                width: width as u16,
                ..working_row
            };
            frame.render_widget(Paragraph::new(line), rect);
        }
        if let Some(chat) = &self.chat {
            chat.render_popup(frame, body, theme);
        }
        self.layout = Layout {
            lines: built.lines,
            turns: built.turns,
            code_blocks: built.code_blocks,
            cursor,
            max_top,
            page: height,
            older,
        };
    }

    fn on_action(&mut self, action: Action, _cx: &ViewCx, effects: &mut Vec<Effect>) -> bool {
        let Some(top) = self.view().map(|v| v.top) else {
            return false;
        };
        // Moving puts the cursor back at the middle of the view.
        let moves = matches!(
            action,
            Action::MoveDown
                | Action::MoveUp
                | Action::GoTop
                | Action::GoBottom
                | Action::PageDown
                | Action::PageUp
                | Action::NextTurn
                | Action::PrevTurn
        );
        if moves && let Some(view) = self.view() {
            view.pinned = None;
            view.selected_block = None;
        }
        match action {
            Action::MoveDown => self.scroll_to(top + 1),
            Action::MoveUp => {
                self.scroll_to(top.saturating_sub(1));
                self.maybe_load_older(effects);
            }
            Action::GoTop => {
                self.scroll_to(0);
                self.maybe_load_older(effects);
            }
            Action::GoBottom => self.scroll_to(self.layout.max_top),
            // A page keeps two rows of the last one in view, to read on from.
            Action::PageDown => self.scroll_to(top + self.layout.page.saturating_sub(2).max(1)),
            Action::PageUp => {
                self.scroll_to(top.saturating_sub(self.layout.page.saturating_sub(2).max(1)));
                self.maybe_load_older(effects);
            }
            Action::NextTurn => {
                let next = self
                    .layout
                    .turns
                    .iter()
                    .map(|t| t.start_line)
                    .find(|&start| start > top);
                self.scroll_to(next.unwrap_or(self.layout.max_top));
            }
            Action::PrevTurn => {
                let prev = self
                    .layout
                    .turns
                    .iter()
                    .map(|t| t.start_line)
                    .rfind(|&start| start < top);
                self.scroll_to(prev.unwrap_or(0));
                self.maybe_load_older(effects);
            }
            Action::NextCodeBlock => self.select_code_block(true, top, effects),
            Action::PrevCodeBlock => self.select_code_block(false, top, effects),
            Action::CopyCodeBlock => self.copy_code_block(top, effects),
            Action::FoldEntry | Action::UnfoldEntry => {
                let Some(id) = self.layout.cursor else {
                    return true;
                };
                let folded_turn = self.turn_of(id).map(|t| t.key);
                if let Some(view) = self.view() {
                    view.pinned = Some(id);
                    view.selected_block = None;
                    if let Some(key) = folded_turn.filter(|k| view.folded.contains(k)) {
                        // The entry is hidden in a folded turn: `zo` opens the turn.
                        if action == Action::UnfoldEntry {
                            view.folded.remove(&key);
                            view.follow = false;
                        }
                    } else if action == Action::UnfoldEntry {
                        view.collapsed.remove(&id);
                        view.expanded.insert(id);
                        // Stay where you are rather than following the bottom past it.
                        view.follow = false;
                    } else {
                        view.expanded.remove(&id);
                        view.collapsed.insert(id);
                    }
                }
            }
            Action::FoldTurn | Action::UnfoldTurn => {
                let Some(turn) = self.layout.cursor.and_then(|id| self.turn_of(id)).cloned() else {
                    return true;
                };
                if let Some(view) = self.view() {
                    view.pinned = Some(turn.key);
                    view.selected_block = None;
                    if action == Action::FoldTurn {
                        view.folded.insert(turn.key);
                        // Stay on the folded turn rather than drifting below it.
                        view.follow = false;
                        view.top = turn.start_line;
                    } else {
                        view.folded.remove(&turn.key);
                        for id in &turn.entries {
                            view.collapsed.remove(id);
                            view.expanded.insert(*id);
                        }
                        view.follow = false;
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn search_rows(&self, _cx: &ViewCx) -> Vec<String> {
        self.layout.lines.iter().map(fmt::line_plain_text).collect()
    }

    fn current_row(&self, _cx: &ViewCx) -> usize {
        self.agent
            .as_ref()
            .and_then(|a| self.views.get(a))
            .map_or(0, |v| v.top)
    }

    fn goto_row(&mut self, row: usize, _cx: &ViewCx, _effects: &mut Vec<Effect>) {
        if let Some(view) = self.view() {
            view.selected_block = None;
        }
        // Leave a line of context above the match.
        self.scroll_to(row.saturating_sub(1));
    }
}
