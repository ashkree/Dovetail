//! Messages as HTML. The page inserts it as it is, so nothing from outside may pass unescaped:
//! HTML in a message shows as text, and only web links, file names and a report's sources can
//! be pressed. The classes are the page's parts (`ui/src/parts`); the page's rules forbid
//! `style` attributes.

use dovetail_api::research::Evidence;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeStream, html};

use crate::colour::{self, Kind};

/// Markdown, as agents write it. A message that is still arriving may stop anywhere.
pub fn markdown(text: &str) -> String {
    render(text, None)
}

/// A research report: as [`markdown`], with each citation (`[F3]`, `[S12]`, `[F1, S2]`) as a
/// numbered button. Also returns what is cited, in the order of the numbers.
pub fn report(text: &str) -> (String, Vec<Evidence>) {
    let mut cited = Vec::new();
    let html = render(text, Some(&mut cited));
    (html, cited)
}

/// What the open link turned into.
#[derive(Clone, Copy, PartialEq)]
enum Link {
    None,
    Web,
    File,
    /// Nothing to press: only its words show.
    Dropped,
}

fn render(text: &str, mut cited: Option<&mut Vec<Evidence>>) -> String {
    let parser = Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH);
    let mut out = String::with_capacity(text.len() * 3 / 2);
    // Links do not nest, so one value says what the open one is.
    let mut link = Link::None;
    // In a block of code nothing is pressed.
    let mut code: Option<String> = None;
    html::push_html(
        &mut out,
        // Merged, so that `[F3]` arrives whole.
        TextMergeStream::new(parser).filter_map(|event| {
            Some(match event {
                Event::Html(html) | Event::InlineHtml(html) => Event::Text(html),
                Event::Start(Tag::HtmlBlock) => Event::Html("<p>".into()),
                Event::End(TagEnd::HtmlBlock) => Event::Html("</p>".into()),
                Event::Start(Tag::Link { dest_url, .. }) => {
                    if is_web_link(&dest_url) {
                        link = Link::Web;
                        Event::Html(format!("<a href=\"{}\">", plain(&dest_url)).into())
                    } else if let Some(file) = file_ref(&dest_url, true) {
                        link = Link::File;
                        Event::Html(file.start().into())
                    } else {
                        link = Link::Dropped;
                        return None;
                    }
                }
                Event::End(TagEnd::Link) => {
                    let end = match std::mem::replace(&mut link, Link::None) {
                        Link::Web => "</a>",
                        Link::File => "</button>",
                        Link::Dropped | Link::None => return None,
                    };
                    Event::Html(end.into())
                }
                // The page loads nothing from the web: a picture shows as its description.
                Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => return None,
                Event::Start(Tag::CodeBlock(kind)) => {
                    code = Some(match &kind {
                        CodeBlockKind::Fenced(name) => name.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    });
                    Event::Html(code_start(&kind).into())
                }
                Event::End(TagEnd::CodeBlock) => {
                    code = None;
                    Event::Html("</code></pre></div>".into())
                }
                // Without its alignments, which would become `style` attributes.
                Event::Start(Tag::Table(_)) => Event::Html("<table class=\"Table\">".into()),
                Event::Code(name) if link == Link::None => match file_ref(&name, true) {
                    Some(file) => {
                        Event::Html(format!("{}{}</button>", file.start(), plain(&name)).into())
                    }
                    None => Event::Code(name),
                },
                Event::Text(words) if code.is_some() => {
                    let language = code.as_deref().unwrap_or_default();
                    Event::Html(coloured(language, &words).into())
                }
                Event::Text(words) if link == Link::None => {
                    Event::Html(pressable(&words, cited.as_deref_mut()).into())
                }
                other => other,
            })
        }),
    );
    out
}

/// `words` as HTML, with the files they name and, in a report, its citations as buttons.
fn pressable(words: &str, cited: Option<&mut Vec<Evidence>>) -> String {
    let mut out = String::with_capacity(words.len());
    let mut rest = words;
    if let Some(cited) = cited {
        while let Some((before, ids, after)) = next_citation(rest) {
            out.push_str(&files(before));
            for id in ids {
                let n = cited.iter().position(|c| *c == id).unwrap_or_else(|| {
                    cited.push(id);
                    cited.len() - 1
                }) + 1;
                out.push_str(&format!(
                    "<button type=\"button\" class=\"Pressable Corners TextLink SourceNumber\" \
                     data-cite=\"{id}\" aria-label=\"Source {n}\">{n}</button>"
                ));
            }
            rest = after;
        }
    }
    out.push_str(&files(rest));
    out
}

/// The first `[F3]`, `[S2]` or `[F1, S2]` in `text`: what is before it, what it cites, and what
/// follows.
fn next_citation(text: &str) -> Option<(&str, Vec<Evidence>, &str)> {
    for (at, _) in text.match_indices('[') {
        let inside = &text[at + 1..];
        let Some(end) = inside.find(']') else { break };
        let ids: Option<Vec<_>> = inside[..end]
            .split(',')
            // `Evidence::parse` also takes brackets, which do not belong inside these.
            .map(|id| Evidence::parse(id).filter(|_| !id.contains('[')))
            .collect();
        if let Some(ids) = ids {
            return Some((&text[..at], ids, &inside[end + 1..]));
        }
    }
    None
}

/// `text` as HTML, with each file it names as a button.
fn files(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for word in text.split_whitespace() {
        let name = word
            .trim_start_matches(['(', '[', '{', '"', '\'', '<'])
            .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\'', '>']);
        let Some(file) = file_ref(name, false) else {
            continue;
        };
        // `name` is a piece of `text`, so its place is its address in it.
        let at = name.as_ptr() as usize - text.as_ptr() as usize;
        out.push_str(&plain(&text[done..at]));
        out.push_str(&format!("{}{}</button>", file.start(), plain(name)));
        done = at + name.len();
    }
    out.push_str(&plain(&text[done..]));
    out
}

/// A file named in a message, and the lines meant.
#[derive(Debug, PartialEq, Eq)]
pub struct FileRef<'a> {
    /// The name, without the lines.
    pub path: &'a str,
    /// The first and last line meant.
    pub lines: Option<(u32, u32)>,
}

impl FileRef<'_> {
    /// The `FileLink` part up to its words.
    fn start(&self) -> String {
        let lines = self
            .lines
            .map(|(from, to)| format!(" data-from=\"{from}\" data-to=\"{to}\""))
            .unwrap_or_default();
        format!(
            "<button type=\"button\" class=\"Pressable Corners TextLink FileLink\" \
             data-file=\"{}\"{lines}>",
            plain(self.path)
        )
    }
}

/// Endings that make a bare name a file, such as `Cargo.toml`.
const ENDINGS: &str = "c conf cpp css csv env go h hpp html ini java js json jsx kt lock md \
                       ndjson py rb rs sh sql svg swift toml ts tsx txt xml yaml yml";

/// Whether `word` names a file, with `:12`, `:12-20` or `#L12` behind it or not. A name without
/// a folder counts only with a known ending, and in running text only with a line. Whether there
/// is such a file, the core says when it is asked for.
pub fn file_ref(word: &str, code: bool) -> Option<FileRef<'_>> {
    let (path, lines) = match word.split_once("#L").or_else(|| word.split_once(':')) {
        Some((path, lines)) => (path, Some(line_range(lines)?)),
        None => (word, None),
    };
    let fits = |c: char| c.is_alphanumeric() || "._-/~@+".contains(c);
    if path.len() > 400 || !path.chars().all(fits) || path.starts_with('-') || path.contains("//") {
        return None;
    }
    let folder = path.contains('/');
    let name = path.rsplit('/').next()?;
    let (stem, ending) = name.rsplit_once('.').unwrap_or((name, ""));
    let ended = !ending.is_empty()
        && ending.len() <= 10
        && ending.chars().all(|c| c.is_ascii_alphanumeric())
        && ending.chars().any(|c| c.is_ascii_alphabetic())
        && (folder || !stem.is_empty());
    let known = ended && ENDINGS.split_whitespace().any(|e| e == ending);
    let plain_name = matches!(name, "Makefile" | "Dockerfile");
    let is_file = (folder && (ended || plain_name)) || (known && (code || lines.is_some()));
    (is_file || (code && plain_name)).then_some(FileRef { path, lines })
}

/// `12`, `12-20`, `12-L20`, or `12:5` for line 12, column 5.
fn line_range(text: &str) -> Option<(u32, u32)> {
    let number = |n: &str| n.parse::<u32>().ok().filter(|n| *n > 0);
    if let Some((from, to)) = text.split_once('-') {
        let from = number(from)?;
        return Some((from, number(to.trim_start_matches('L'))?.max(from)));
    }
    let line = match text.split_once(':') {
        Some((line, column)) => number(column).and(number(line))?,
        None => number(text)?,
    };
    Some((line, line))
}

/// Text that is not markdown, such as what the user typed: line breaks stay, an empty line
/// starts a new paragraph.
pub fn typed(text: &str) -> String {
    let paragraphs = text.trim().split("\n\n").filter(|p| !p.trim().is_empty());
    paragraphs
        .map(|p| {
            format!(
                "<p>{}</p>",
                plain(p.trim_matches('\n')).replace('\n', "<br>")
            )
        })
        .collect()
}

/// A piece of code or output under `name`.
pub fn code(name: &str, text: &str) -> String {
    let start = code_start(&CodeBlockKind::Fenced(name.into()));
    format!("{start}{}</code></pre></div>", plain(text))
}

/// A longer piece of code (bytes) in a message has no colours: a message is made anew with every
/// word that arrives.
const COLOURED: usize = 20_000;

/// `text` in `language` as HTML, with its comments and the language's own words marked for the
/// code colours.
fn coloured(language: &str, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (kind, part) in colour::pieces(language, text, COLOURED) {
        match kind {
            Kind::Plain => out.push_str(&plain(part)),
            Kind::Comment => out.push_str(&format!("<span class=\"c\">{}</span>", plain(part))),
            Kind::Word => out.push_str(&format!("<span class=\"t\">{}</span>", plain(part))),
        }
    }
    out
}

/// `text` as HTML that shows it exactly as written.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// `text` with every character that shows as nothing, or reorders what stands around it, written
/// as its number. Line breaks and tabs stay. For what the user judges by before saying yes.
pub fn visible(text: &str) -> String {
    let hidden = |c: char| {
        (c.is_control() && c != '\n' && c != '\t')
            || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    let text = text.replace("\r\n", "\n");
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if hidden(c) {
            out.push_str(&format!("⟨U+{:04X}⟩", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether the user may open `url` from a message: the pages a browser shows, and nothing that
/// runs in this window or opens a file.
pub fn is_web_link(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    url.starts_with("https://") || url.starts_with("http://")
}

/// The `CodeBlock` part up to the code itself.
fn code_start(kind: &CodeBlockKind<'_>) -> String {
    let name = match kind {
        CodeBlockKind::Fenced(name) if !name.trim().is_empty() => plain(name.trim()),
        _ => "text".into(),
    };
    format!(
        "<div class=\"CodeBlock\"><header><span class=\"name\">{name}</span>\
         <button type=\"button\" class=\"Pressable Corners Tab\" data-do=\"copy\">Copy</button>\
         </header><pre><code>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page trusts this HTML completely, so a message must not be able to add a tag, an
    /// attribute or a link of its own.
    #[test]
    fn text_from_outside_stays_text() {
        let nasty = [
            "<script>alert(1)</script>",
            "Hi <img src=x onerror=alert(1)> there",
            "<div onclick=\"alert(1)\">\n\nmore\n\n</div>",
            "[press](javascript:alert(1))",
            "[press](JaVaScRiPt:alert(1)) [file](file:///etc/passwd) [data](data:text/html,x)",
            "![x](https://example.com/\"onerror=\"alert(1))",
            "<https://example.com/\"onmouseover=\"alert(1)>",
            "[a](https://example.com/?\"onclick=\"alert(1) \"title\\\" onclick=alert(1)\")",
            "```<script>alert(1)</script>\n</code></pre><script>alert(1)</script>\n```",
            "```\"onclick=\"alert(1)\nx\n```",
            "`</code><script>alert(1)</script>`",
            "| <script> | b |\n|:-:|--:|\n| <img src=x> | c |",
            "<!-- hidden --> <?php ?> &lt;script&gt;",
            "[^1]: <script>alert(1)</script>",
            "src/\"onclick=\"alert(1).rs `a/b\"onfocus=\"x.rs` [f](a/b.rs\"onclick=1)",
            "[F1\"><img src=x>] [F1, <b>] [S99999999999999999999] a/<img>.rs:1",
            "[the [S1] file](docs/plan.md:3) `[S2] <script>/x.rs`",
            "```rust\n// <b>\nlet x = \"<script>\"; /* </code></pre>\n<img src=x>\n```",
            "```html\n<!-- <b> --><script>if (1) {}</script>\n```",
        ];
        for text in nasty {
            for html in [
                markdown(text),
                report(text).0,
                typed(text),
                code(text, text),
            ] {
                only_our_tags(&html, text);
            }
        }
        assert!(markdown("[a](https://example.com)").contains("<a href=\"https://example.com\">"));
    }

    /// A number must lead to what the report cites there, and only what names a file may be
    /// pressed as one.
    #[test]
    fn citations_are_numbered_and_files_are_found() {
        let (html, cited) = report("One [S12]. Two [F3, S12] and `[S9]`, not [3] or [x].");
        let ids: Vec<_> = cited.iter().map(ToString::to_string).collect();
        assert_eq!(ids, ["S12", "F3"]);
        assert!(html.contains("data-cite=\"F3\" aria-label=\"Source 2\">2</button>"));
        assert!(
            html.contains("<code>[S9]</code>, not [3] or [x]."),
            "{html}"
        );

        let found = |word, code| file_ref(word, code).map(|f| (f.path, f.lines));
        assert_eq!(
            found("src/a.rs:38-45", false),
            Some(("src/a.rs", Some((38, 45))))
        );
        assert_eq!(found("a.rs:7:3", false), Some(("a.rs", Some((7, 7)))));
        assert_eq!(
            found("../docs/b.md#L2", false),
            Some(("../docs/b.md", Some((2, 2))))
        );
        assert_eq!(found("Cargo.toml", true), Some(("Cargo.toml", None)));
        for not in [
            "and/or",
            "e.g.",
            "v1.2",
            "1/2.5",
            "Cargo.toml",
            "https://a.io/x.js",
        ] {
            assert_eq!(found(not, false), None, "{not}");
        }
        let html = markdown("See (crates/x/src/lib.rs:3).");
        assert!(html.contains("data-file=\"crates/x/src/lib.rs\" data-from=\"3\" data-to=\"3\">"));
        assert!(
            html.ends_with("crates/x/src/lib.rs:3</button>).</p>\n"),
            "{html}"
        );
    }

    /// Every `<` in `html` must start a tag that this file or the markdown writer makes, letter
    /// for letter; a web link may be the only one with something from outside in it.
    fn only_our_tags(html: &str, from: &str) {
        const BARE: &str = "p br hr h1 h2 h3 h4 h5 h6 ul ol li blockquote pre code em strong del \
                            thead tbody tr th td header";
        const EXACT: [&str; 6] = [
            "div class=\"CodeBlock\"",
            "span class=\"name\"",
            "span class=\"c\"",
            "span class=\"t\"",
            "button type=\"button\" class=\"Pressable Corners Tab\" data-do=\"copy\"",
            "table class=\"Table\"",
        ];
        for part in html.split('<').skip(1) {
            let tag = part.split('>').next().unwrap_or_default();
            if tag.starts_with("button type=\"button\" class=\"Pressable Corners TextLink ") {
                assert!(is_our_button(tag), "<{tag}> came out of {from:?}:\n{html}");
                continue;
            }
            let name = tag.trim_end_matches(" /");
            let link = name
                .strip_prefix("a href=\"")
                .and_then(|rest| rest.strip_suffix('"'))
                .is_some_and(|url| is_web_link(url) && !url.contains('"'));
            let ours = name.starts_with('/')
                || link
                || EXACT.contains(&name)
                || BARE.split_whitespace().any(|bare| bare == name);
            assert!(ours, "<{tag}> came out of {from:?}:\n{html}");
        }
    }

    /// A file name or a source number: its attributes, each with a value that cannot end early.
    fn is_our_button(tag: &str) -> bool {
        let Some((_, rest)) = tag.split_once("TextLink ") else {
            return false;
        };
        // The pieces between quotes: class rest, then `name=`, value, `name=`, value, ...
        let mut pieces = rest.split('"');
        let kind = pieces.next();
        let names: Vec<_> = pieces
            .step_by(2)
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .collect();
        match kind {
            Some("SourceNumber") => names == ["data-cite=", "aria-label="],
            Some("FileLink") => {
                names == ["data-file="] || names == ["data-file=", "data-from=", "data-to="]
            }
            _ => false,
        }
    }
}
