//! Markdown to styled lines, tuned for reading (Decision 16): a blank row between paragraphs,
//! list items, headings and code blocks; bold, italic and code each keep their style and get
//! their own colour; off-white body text. Long code lines wrap to the available width with a dim
//! continuation mark; a table too wide for the width narrows its widest columns and wraps text
//! inside cells.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::wrap::{BREAK, line_width, wrap_spans, wrap_verbatim};
use crate::theme::Theme;

/// Narrowest width a paragraph is wrapped to, however deep it is nested.
const MIN_TEXT_WIDTH: usize = 12;

/// Leading indent of a code block line.
pub(super) const CODE_INDENT: &str = "  ";

/// Dim continuation mark prefixed to wrapped rows inside a code block, aligned with [`CODE_INDENT`].
pub(super) const CODE_CONTINUATION: &str = "  ↳ ";

/// Wraps verbatim lines (code blocks, shell output) to `width` cells with [`CODE_INDENT`] on each
/// logical line and [`CODE_CONTINUATION`] on wrapped continuation rows.
pub(super) fn wrap_code_lines(
    text: &str,
    width: usize,
    style: Style,
    dim: Style,
) -> Vec<Vec<Span<'static>>> {
    let first_room = width.saturating_sub(CODE_INDENT.width());
    let cont_room = width.saturating_sub(CODE_CONTINUATION.width());
    let mut lines = Vec::new();
    for raw in text.trim_end_matches('\n').split('\n') {
        for (i, part) in wrap_verbatim(raw, first_room, cont_room)
            .into_iter()
            .enumerate()
        {
            if i == 0 {
                lines.push(vec![Span::styled(format!("{CODE_INDENT}{part}"), style)]);
            } else {
                lines.push(vec![
                    Span::styled(CODE_CONTINUATION, dim),
                    Span::styled(part.to_string(), style),
                ]);
            }
        }
    }
    lines
}

/// The badge rendered on every code block's header line.
pub const COPY_BADGE: &str = "[copy]";

/// One rendered code block and where it sits in [`Rendered::lines`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeBlock {
    /// Language label from a fenced block, or `None` for unlabelled/indented blocks.
    pub lang: Option<String>,
    /// Exact code text without fences, leading indent, or continuation wrap marks.
    pub raw: String,
    /// Line index of the code block's header line (`rust  [copy]` or `[copy]`).
    pub header_line: usize,
    /// First line index of the code block body (inclusive).
    pub start_line: usize,
    /// One past the last line index of the code block body (exclusive).
    pub end_line: usize,
}

/// Output of [`render_with_blocks`]: styled lines and the code blocks rendered inside them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// Styled lines, at most `width` cells wide.
    pub lines: Vec<Line<'static>>,
    /// Code blocks in document order.
    pub code_blocks: Vec<CodeBlock>,
}

/// Renders `text` to lines at most `width` cells wide.
pub fn render(text: &str, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    render_with_blocks(text, width, theme).lines
}

/// Renders `text` to lines at most `width` cells wide, also capturing each rendered code block.
pub fn render_with_blocks(text: &str, width: usize, theme: &Theme) -> Rendered {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut r = Renderer::new(width, theme);
    for event in Parser::new_ext(text, options) {
        r.event(event);
    }
    r.finish()
}

/// A block that indents what is inside it.
enum Container {
    Quote,
    Item { marker: String, used: bool },
}

struct Table {
    rows: Vec<Vec<Vec<Span<'static>>>>,
    header_rows: usize,
    row: Vec<Vec<Span<'static>>>,
}

struct OpenCodeBlock {
    lang: Option<String>,
    header_line: usize,
    raw: String,
}

struct Renderer<'t> {
    theme: &'t Theme,
    width: usize,
    out: Vec<Line<'static>>,
    code_blocks: Vec<CodeBlock>,
    spans: Vec<Span<'static>>,
    styles: Vec<Style>,
    containers: Vec<Container>,
    /// Next number of each open list; `None` for a bullet list.
    lists: Vec<Option<u64>>,
    code: Option<OpenCodeBlock>,
    link: Option<String>,
    table: Option<Table>,
    in_head: bool,
}

impl<'t> Renderer<'t> {
    fn new(width: usize, theme: &'t Theme) -> Self {
        Self {
            theme,
            width,
            out: Vec::new(),
            code_blocks: Vec::new(),
            spans: Vec::new(),
            styles: Vec::new(),
            containers: Vec::new(),
            lists: Vec::new(),
            code: None,
            link: None,
            table: None,
            in_head: false,
        }
    }

    fn finish(mut self) -> Rendered {
        self.flush();
        while self.out.last().is_some_and(is_blank) {
            self.out.pop();
        }
        let len = self.out.len();
        for block in &mut self.code_blocks {
            block.end_line = block.end_line.min(len);
            block.start_line = block.start_line.min(block.end_line);
        }
        Rendered {
            lines: self.out,
            code_blocks: self.code_blocks,
        }
    }

    fn style(&self) -> Style {
        self.styles
            .iter()
            .fold(self.theme.body(), |base, s| base.patch(*s))
    }

    fn push_style(&mut self, style: Style) {
        self.styles.push(style);
    }

    fn pop_style(&mut self) {
        self.styles.pop();
    }

    fn blank(&mut self) {
        if !self.out.is_empty() && !self.out.last().is_some_and(is_blank) {
            self.out.push(Line::default());
        }
    }

    /// Prefixes for the first line of a block and for the rest, from the open containers. The
    /// first call inside an item takes its marker.
    fn prefixes(&mut self) -> (Vec<Span<'static>>, Vec<Span<'static>>) {
        let dim = self.theme.dim();
        let mut first = Vec::new();
        let mut rest = Vec::new();
        for container in &mut self.containers {
            match container {
                Container::Quote => {
                    first.push(Span::styled("│ ", dim));
                    rest.push(Span::styled("│ ", dim));
                }
                Container::Item { marker, used } => {
                    let pad = " ".repeat(marker.chars().count());
                    first.push(if *used {
                        Span::raw(pad.clone())
                    } else {
                        Span::styled(marker.clone(), dim)
                    });
                    rest.push(Span::raw(pad));
                    *used = true;
                }
            }
        }
        (first, rest)
    }

    fn emit(&mut self, lines: Vec<Vec<Span<'static>>>) {
        let (first, rest) = self.prefixes();
        for (i, body) in lines.into_iter().enumerate() {
            let mut line = if i == 0 { first.clone() } else { rest.clone() };
            line.extend(body);
            self.out.push(Line::from(line));
        }
    }

    /// Wraps and emits the paragraph being collected.
    fn flush(&mut self) {
        if self.spans.is_empty() {
            return;
        }
        let spans = std::mem::take(&mut self.spans);
        let room = self.width.saturating_sub(self.indent()).max(MIN_TEXT_WIDTH);
        let lines = wrap_spans(&spans, room);
        self.emit(lines);
    }

    fn event(&mut self, event: Event) {
        let theme = self.theme;
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if let Some(code) = self.code.as_mut() {
                    code.raw.push_str(&text);
                } else {
                    let style = self.style();
                    self.spans.push(Span::styled(text.to_string(), style));
                }
            }
            Event::Code(text) => {
                let style = self.style().fg(theme.code);
                self.spans.push(Span::styled(text.to_string(), style));
            }
            Event::SoftBreak => {
                let style = self.style();
                self.spans.push(Span::styled(" ", style));
            }
            Event::HardBreak => self.spans.push(Span::raw(BREAK)),
            Event::Rule => {
                self.flush();
                self.blank();
                let rule = "─".repeat(self.width.min(40));
                self.emit(vec![vec![Span::styled(rule, theme.dim())]]);
                self.blank();
            }
            Event::TaskListMarker(done) => {
                if let Some(Container::Item { marker, .. }) = self
                    .containers
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, Container::Item { .. }))
                {
                    *marker = if done { "☑ " } else { "☐ " }.to_string();
                }
            }
            Event::Html(text) | Event::InlineHtml(text) => {
                self.spans.push(Span::styled(text.to_string(), theme.dim()));
            }
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        let theme = self.theme;
        match tag {
            Tag::Paragraph => {
                self.flush();
                self.blank();
            }
            Tag::Heading { .. } => {
                self.flush();
                self.blank();
                self.push_style(theme.accent());
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.blank();
                self.containers.push(Container::Quote);
                self.push_style(theme.dim());
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.blank();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let info = info.trim();
                        (!info.is_empty()).then(|| info.to_string())
                    }
                    CodeBlockKind::Indented => None,
                };
                let header_line = self.out.len();
                let avail = self.width.saturating_sub(self.indent());
                let header = code_block_header(lang.as_deref(), avail, theme);
                self.emit(vec![header]);
                self.code = Some(OpenCodeBlock {
                    lang,
                    header_line,
                    raw: String::new(),
                });
            }
            Tag::List(start) => {
                self.flush();
                self.lists.push(start);
            }
            Tag::Item => {
                self.flush();
                self.blank();
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}. ");
                        *n += 1;
                        m
                    }
                    _ => "• ".to_string(),
                };
                self.containers.push(Container::Item {
                    marker,
                    used: false,
                });
            }
            Tag::Emphasis => {
                self.push_style(Style::new().fg(theme.italic).add_modifier(Modifier::ITALIC))
            }
            Tag::Strong => {
                self.push_style(Style::new().fg(theme.bold).add_modifier(Modifier::BOLD))
            }
            Tag::Strikethrough => self.push_style(
                Style::new()
                    .fg(theme.dim)
                    .add_modifier(Modifier::CROSSED_OUT),
            ),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.link = Some(dest_url.to_string());
                self.push_style(
                    Style::new()
                        .fg(theme.link)
                        .add_modifier(Modifier::UNDERLINED),
                );
            }
            Tag::Table(_) => {
                self.flush();
                self.blank();
                self.table = Some(Table {
                    rows: Vec::new(),
                    header_rows: 0,
                    row: Vec::new(),
                });
            }
            Tag::TableHead => self.in_head = true,
            Tag::TableRow | Tag::TableCell => {}
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.flush(),
            TagEnd::Heading(_) => {
                self.flush();
                self.pop_style();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.containers.pop();
                self.pop_style();
            }
            TagEnd::CodeBlock => {
                let block = self.code.take().unwrap_or(OpenCodeBlock {
                    lang: None,
                    header_line: self.out.len(),
                    raw: String::new(),
                });
                let raw = block.raw.trim_end_matches('\n').to_string();
                let style = self.theme.fg(self.theme.code);
                let dim = self.theme.dim();
                let avail = self.width.saturating_sub(self.indent());
                let lines = wrap_code_lines(&raw, avail, style, dim);
                let start_line = self.out.len();
                self.emit(lines);
                let end_line = self.out.len();
                self.code_blocks.push(CodeBlock {
                    lang: block.lang,
                    raw,
                    header_line: block.header_line,
                    start_line,
                    end_line,
                });
                self.blank();
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::Item => {
                self.flush();
                self.containers.pop();
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => self.pop_style(),
            TagEnd::Link | TagEnd::Image => {
                self.pop_style();
                if let Some(url) = self.link.take()
                    && !url.is_empty()
                {
                    self.spans
                        .push(Span::styled(format!(" ({url})"), self.theme.dim()));
                }
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.spans);
                if let Some(table) = self.table.as_mut() {
                    table.row.push(cell);
                }
            }
            TagEnd::TableHead => {
                self.in_head = false;
                if let Some(table) = self.table.as_mut() {
                    let row = std::mem::take(&mut table.row);
                    table.rows.push(row);
                    table.header_rows += 1;
                }
            }
            TagEnd::TableRow => {
                if let Some(table) = self.table.as_mut() {
                    let row = std::mem::take(&mut table.row);
                    table.rows.push(row);
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.render_table(table);
                }
                self.blank();
            }
            _ => {}
        }
    }

    fn render_table(&mut self, table: Table) {
        let theme = self.theme;
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        let natural: Vec<usize> = (0..columns)
            .map(|c| {
                table
                    .rows
                    .iter()
                    .filter_map(|row| row.get(c))
                    .map(|cell| line_width(cell))
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let room = self.width.saturating_sub(self.indent());
        let widths = fit_columns(&natural, room.saturating_sub(3 * columns.saturating_sub(1)));
        let mut lines = Vec::new();
        for (i, row) in table.rows.iter().enumerate() {
            let header = i < table.header_rows;
            let cells: Vec<Vec<Vec<Span<'static>>>> = widths
                .iter()
                .enumerate()
                .map(|(c, width)| {
                    let cell = row.get(c).cloned().unwrap_or_default();
                    let cell = if header {
                        cell.into_iter()
                            .map(|s| Span::styled(s.content, s.style.patch(theme.accent())))
                            .collect()
                    } else {
                        cell
                    };
                    if line_width(&cell) <= *width {
                        vec![cell]
                    } else {
                        wrap_spans(&cell, *width)
                    }
                })
                .collect();
            let height = cells.iter().map(Vec::len).max().unwrap_or(1);
            for r in 0..height {
                let mut line: Vec<Span<'static>> = Vec::new();
                for (c, width) in widths.iter().enumerate() {
                    if c > 0 {
                        line.push(Span::styled(" │ ", theme.dim()));
                    }
                    let part = cells[c].get(r).cloned().unwrap_or_default();
                    let used = line_width(&part);
                    line.extend(part);
                    if c + 1 < columns {
                        line.push(Span::raw(" ".repeat(width.saturating_sub(used))));
                    }
                }
                lines.push(line);
            }
            if header && i + 1 == table.header_rows {
                let rule: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
                lines.push(vec![Span::styled(rule.join("─┼─"), theme.dim())]);
            }
        }
        self.emit(lines);
    }

    /// Cells taken by the open containers' prefixes.
    fn indent(&self) -> usize {
        self.containers
            .iter()
            .map(|c| match c {
                Container::Quote => 2,
                Container::Item { marker, .. } => marker.chars().count(),
            })
            .sum()
    }
}

/// Narrowest a table column is squeezed to.
const MIN_COLUMN_WIDTH: usize = 6;

/// Column widths that fit `room` cells: columns narrower than an even share keep their width,
/// the rest split what is left evenly. Never below [`MIN_COLUMN_WIDTH`] (or the column's own
/// width), so a very narrow pane still clips rather than wrapping a letter per row.
fn fit_columns(natural: &[usize], room: usize) -> Vec<usize> {
    if natural.iter().sum::<usize>() <= room {
        return natural.to_vec();
    }
    let mut fixed = vec![false; natural.len()];
    let mut left = room;
    loop {
        let open = fixed.iter().filter(|f| !**f).count();
        if open == 0 {
            break;
        }
        let share = left / open;
        let mut changed = false;
        for (c, w) in natural.iter().enumerate() {
            if !fixed[c] && *w <= share {
                fixed[c] = true;
                left -= w;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let open = fixed.iter().filter(|f| !**f).count().max(1);
    let (share, mut extra) = (left / open, left % open);
    natural
        .iter()
        .zip(&fixed)
        .map(|(w, fixed)| {
            if *fixed {
                return *w;
            }
            let bonus = usize::from(extra > 0);
            extra = extra.saturating_sub(1);
            (share + bonus).max(MIN_COLUMN_WIDTH.min(*w))
        })
        .collect()
}

/// Builds the subtle top header line for a code block (`rust  [copy]` or `[copy]`), keeping
/// `[copy]` as its own span so callers can highlight it when selected.
fn code_block_header(lang: Option<&str>, avail: usize, theme: &Theme) -> Vec<Span<'static>> {
    let dim = theme.dim();
    let badge = Span::styled(COPY_BADGE, dim);
    let Some(lang) = lang else {
        return vec![badge];
    };
    const SEP: &str = "  ";
    let badge_w = COPY_BADGE.width();
    let sep_w = SEP.width();
    if lang.width() + sep_w + badge_w <= avail {
        vec![
            Span::styled(lang.to_string(), dim),
            Span::styled(SEP, dim),
            badge,
        ]
    } else if avail > sep_w + badge_w {
        let room = avail - sep_w - badge_w;
        vec![
            Span::styled(crate::fmt::truncate(lang, room), dim),
            Span::styled(SEP, dim),
            badge,
        ]
    } else {
        vec![badge]
    }
}

fn is_blank(line: &Line) -> bool {
    line.spans.iter().all(|s| s.content.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    fn theme() -> Theme {
        Theme::dusk()
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    fn find<'a>(lines: &'a [Line<'static>], needle: &str) -> &'a Span<'static> {
        lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.contains(needle))
            .unwrap_or_else(|| panic!("no span containing {needle:?}"))
    }

    #[test]
    fn bold_italic_and_code_keep_their_style_and_get_their_own_colour() {
        let t = theme();
        let lines = render("a **bold** and *italic* and `code` word", 80, &t);
        let bold = find(&lines, "bold");
        assert_eq!(bold.style.fg, Some(t.bold));
        assert!(bold.style.add_modifier.contains(Modifier::BOLD));
        let italic = find(&lines, "italic");
        assert_eq!(italic.style.fg, Some(t.italic));
        assert!(italic.style.add_modifier.contains(Modifier::ITALIC));
        let code = find(&lines, "code");
        assert_eq!(code.style.fg, Some(t.code));
        let body = find(&lines, "a");
        assert_eq!(body.style.fg, Some(t.body));
        assert_ne!(t.body, Color::Rgb(255, 255, 255), "never pure white");
    }

    #[test]
    fn the_three_emphasis_colours_and_the_body_are_all_different() {
        let t = theme();
        let all = [t.body, t.bold, t.italic, t.code];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn a_blank_row_separates_paragraphs() {
        let lines = render("one\n\ntwo", 80, &theme());
        assert_eq!(texts(&lines), vec!["one", "", "two"]);
    }

    #[test]
    fn a_blank_row_separates_list_items() {
        let lines = render("- a\n- b\n- c", 80, &theme());
        assert_eq!(texts(&lines), vec!["• a", "", "• b", "", "• c"]);
    }

    #[test]
    fn blank_rows_surround_headings_and_code_blocks() {
        let lines = render(
            "intro\n\n## Head\n\ntext\n\n```rust\nlet x = 1;\n```\n\nafter",
            80,
            &theme(),
        );
        let t = texts(&lines);
        assert_eq!(
            t,
            vec![
                "intro",
                "",
                "Head",
                "",
                "text",
                "",
                "rust  [copy]",
                "  let x = 1;",
                "",
                "after"
            ]
        );
        assert_eq!(find(&lines, "Head").style.fg, Some(theme().bold));
    }

    #[test]
    fn ordered_lists_number_and_continuation_lines_hang_under_the_text() {
        let lines = render(
            "1. first item that is long enough to wrap onto a second line\n2. second",
            24,
            &theme(),
        );
        let t = texts(&lines);
        assert!(t[0].starts_with("1. first"), "{t:?}");
        assert!(t[1].starts_with("   "), "{t:?}");
        assert!(t.contains(&"2. second".to_string()));
    }

    #[test]
    fn paragraphs_wrap_to_the_width() {
        let lines = render("aaa bbb ccc ddd eee fff ggg hhh", 12, &theme());
        assert!(texts(&lines).iter().all(|l| l.chars().count() <= 12));
        assert!(lines.len() > 1);
    }

    #[test]
    fn short_code_lines_do_not_wrap() {
        let exact = "x".repeat(38);
        let md = format!("```\nlet a = 1;\n\n{exact}\n```");
        let lines = render(&md, 40, &theme());
        let t = texts(&lines);
        assert_eq!(
            t,
            vec![
                "[copy]".to_string(),
                "  let a = 1;".into(),
                "  ".into(),
                format!("  {exact}")
            ]
        );
        assert!(t.iter().all(|l| !l.contains('↳')));
    }

    #[test]
    fn code_blocks_wrap_long_ascii_lines_with_continuation_mark() {
        let t = theme();
        let long = "x".repeat(150);
        let lines = render(&format!("```\n{long}\n```"), 40, &t);
        assert!(lines.len() > 2);
        assert!(lines.iter().all(|l| l.width() <= 40), "{:?}", texts(&lines));

        let rendered = texts(&lines);
        assert_eq!(rendered[0], "[copy]");
        assert!(rendered[1].starts_with("  ") && !rendered[1].starts_with(CODE_CONTINUATION));
        for line in &lines[2..] {
            assert_eq!(line.spans[0].content, CODE_CONTINUATION);
            assert_eq!(line.spans[0].style.fg, Some(t.dim));
            assert_eq!(line.spans[1].style.fg, Some(t.code));
        }

        let joined: String = rendered[1..]
            .iter()
            .enumerate()
            .map(|(i, l)| {
                if i == 0 {
                    l.strip_prefix(CODE_INDENT).expect("code indent")
                } else {
                    l.strip_prefix(CODE_CONTINUATION)
                        .expect("continuation mark")
                }
            })
            .collect();
        assert_eq!(joined, long);
    }

    #[test]
    fn code_blocks_wrap_wide_unicode_characters_by_display_width() {
        let wide = "日本語テスト文字列漢字";
        for width in [13, 14, 16] {
            let lines = render(&format!("```\n{wide}\n```"), width, &theme());
            let rendered = texts(&lines);
            assert!(lines.len() > 2, "width {width}: {rendered:?}");
            assert!(
                lines.iter().all(|l| l.width() <= width),
                "width {width}: {rendered:?}"
            );
            assert_eq!(rendered[0], "[copy]");
            assert!(
                rendered[2..]
                    .iter()
                    .all(|l| l.starts_with(CODE_CONTINUATION))
            );
            let joined: String = rendered[1..]
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    if i == 0 {
                        l.strip_prefix(CODE_INDENT).expect("code indent")
                    } else {
                        l.strip_prefix(CODE_CONTINUATION)
                            .expect("continuation mark")
                    }
                })
                .collect();
            assert_eq!(joined, wide);
        }
    }

    #[test]
    fn code_blocks_inside_blockquotes_and_lists_account_for_container_prefixes() {
        let long = "cargo test -p dovetail-tui --no-fail-fast";
        let quote_md = format!("> ```\n> {long}\n> ```");
        let quote_lines = render(&quote_md, 24, &theme());
        let qt = texts(&quote_lines);
        assert!(quote_lines.len() > 2, "{qt:?}");
        assert!(quote_lines.iter().all(|l| l.width() <= 24), "{qt:?}");
        assert_eq!(qt[0], "│ [copy]");
        assert!(qt[1].starts_with("│   "));
        assert!(qt[2..].iter().all(|l| l.starts_with("│   ↳ ")), "{qt:?}");

        let list_md = format!("1. item\n\n   ```\n   {long}\n   ```");
        let list_lines = render(&list_md, 24, &theme());
        let lt = texts(&list_lines);
        let code_rows: Vec<&Line<'static>> = list_lines.iter().skip(2).collect();
        assert!(code_rows.len() > 2, "{lt:?}");
        assert!(code_rows.iter().all(|l| l.width() <= 24), "{lt:?}");
        assert_eq!(lt[2], "   [copy]");
        assert!(lt[3].starts_with("     "));
        assert!(lt[4..].iter().all(|l| l.starts_with("     ↳ ")), "{lt:?}");
    }

    #[test]
    fn code_blocks_handle_very_narrow_widths_without_panicking() {
        let samples = [
            "```\nabcdef\n```",
            "```\n日本語\n```",
            "> - ```\n>   abcdef\n>   ```",
        ];
        for md in samples {
            for width in 0..=6 {
                let lines = render(md, width, &theme());
                assert!(!lines.is_empty(), "md={md:?} width={width}");
            }
        }
    }

    #[test]
    fn nested_lists_indent() {
        let lines = render("- outer\n  - inner", 80, &theme());
        let t = texts(&lines);
        assert_eq!(t[0], "• outer");
        assert_eq!(t[2], "  • inner");
    }

    #[test]
    fn block_quotes_get_a_bar_and_dim_text() {
        let t = theme();
        let lines = render("> quoted words", 80, &t);
        assert_eq!(texts(&lines), vec!["│ quoted words"]);
        assert_eq!(find(&lines, "quoted").style.fg, Some(t.dim));
    }

    #[test]
    fn tables_align_their_columns() {
        let lines = render("| a | long head |\n| - | - |\n| xx | y |", 80, &theme());
        let t = texts(&lines);
        assert_eq!(t[0], "a  │ long head");
        assert!(t[1].contains("─┼─"));
        assert_eq!(t[2], "xx │ y");
    }

    #[test]
    fn a_table_too_wide_wraps_inside_its_cells() {
        let md =
            "| stage | who |\n| - | - |\n| discovery email to firms | five rental firms nearby |";
        let lines = render(md, 30, &theme());
        let t = texts(&lines);
        assert!(t.iter().all(|l| l.chars().count() <= 30), "{t:?}");
        assert!(t.len() > 3, "{t:?}");
        assert!(t[2].contains(" │ "));
        assert!(t[3].contains(" │ ") || t[3].starts_with(' '));
    }

    #[test]
    fn links_show_their_address_and_task_items_their_box() {
        let lines = render(
            "[docs](https://x.dev)\n\n- [x] done\n- [ ] todo",
            80,
            &theme(),
        );
        let t = texts(&lines);
        assert_eq!(t[0], "docs (https://x.dev)");
        assert!(t.contains(&"☑ done".to_string()));
        assert!(t.contains(&"☐ todo".to_string()));
    }

    #[test]
    fn empty_input_renders_nothing() {
        assert!(render("", 80, &theme()).is_empty());
    }

    #[test]
    fn a_hard_break_starts_a_new_line_without_a_blank_row() {
        let lines = render("one  \ntwo", 80, &theme());
        assert_eq!(texts(&lines), vec!["one", "two"]);
    }

    #[test]
    fn render_with_blocks_extracts_exact_raw_without_fences_indent_or_wrap_marks() {
        let long_cmd =
            "FS_EVAL_VIRTUAL_KEY=dev cargo test -p dovetail-tui --no-fail-fast -- --nocapture";
        let md = format!(
            "Intro.\n\n```bash\n{long_cmd}\necho done\n```\n\nMiddle.\n\n```\nplain line\n```\n\n    indented()\n"
        );
        let rendered = render_with_blocks(&md, 30, &theme());
        let t = texts(&rendered.lines);
        assert_eq!(rendered.code_blocks.len(), 3);

        // First block: fenced with language and wrapped across multiple rows.
        let b0 = &rendered.code_blocks[0];
        assert_eq!(b0.lang.as_deref(), Some("bash"));
        assert_eq!(b0.raw, format!("{long_cmd}\necho done"));
        assert!(!b0.raw.contains("```"));
        assert!(!b0.raw.contains('↳'));
        assert_eq!(t[b0.header_line], "bash  [copy]");
        assert_eq!(b0.start_line, b0.header_line + 1);
        assert!(
            t[b0.start_line..b0.end_line]
                .iter()
                .any(|l| l.starts_with(CODE_CONTINUATION)),
            "rendered body should wrap: {t:?}"
        );

        // Second block: unlabelled fenced block.
        let b1 = &rendered.code_blocks[1];
        assert_eq!(b1.lang, None);
        assert_eq!(b1.raw, "plain line");
        assert_eq!(t[b1.header_line], "[copy]");
        assert_eq!(t[b1.start_line], "  plain line");
        assert_eq!(b1.end_line, b1.start_line + 1);

        // Third block: indented code block.
        let b2 = &rendered.code_blocks[2];
        assert_eq!(b2.lang, None);
        assert_eq!(b2.raw, "indented()");
        assert_eq!(t[b2.header_line], "[copy]");
        assert_eq!(t[b2.start_line], "  indented()");
        assert_eq!(b2.end_line, b2.start_line + 1);
    }

    #[test]
    fn render_with_blocks_handles_empty_code_block_at_end_and_long_lang_label() {
        let empty = render_with_blocks("```\n```", 40, &theme());
        assert_eq!(empty.code_blocks.len(), 1);
        let b = &empty.code_blocks[0];
        assert_eq!(b.raw, "");
        assert!(b.header_line < empty.lines.len());
        assert!(b.start_line <= b.end_line);
        assert!(b.end_line <= empty.lines.len());

        let long_lang = render_with_blocks(
            "```rust,ignore,should_panic,extra\nlet a = 1;\n```",
            20,
            &theme(),
        );
        assert!(
            long_lang.lines.iter().all(|l| l.width() <= 20),
            "{:?}",
            texts(&long_lang.lines)
        );
        assert_eq!(
            long_lang.code_blocks[0].lang.as_deref(),
            Some("rust,ignore,should_panic,extra")
        );
        assert!(
            long_lang.lines[0]
                .spans
                .iter()
                .any(|s| s.content == COPY_BADGE)
        );
    }
}
