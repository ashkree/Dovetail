//! Messages as HTML. The page inserts it as it is, so nothing from outside may pass unescaped:
//! HTML in a message shows as text, and only web links can be pressed. The classes are the
//! page's parts (`ui/src/parts`); the page's rules forbid `style` attributes.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};

/// Markdown, as agents write it. A message that is still arriving may stop anywhere.
pub fn markdown(text: &str) -> String {
    let parser = Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH);
    let mut out = String::with_capacity(text.len() * 3 / 2);
    // Links do not nest, so one flag says whether the open one can be pressed.
    let mut pressable = false;
    html::push_html(
        &mut out,
        parser.filter_map(|event| {
            Some(match event {
                Event::Html(html) | Event::InlineHtml(html) => Event::Text(html),
                Event::Start(Tag::HtmlBlock) => Event::Html("<p>".into()),
                Event::End(TagEnd::HtmlBlock) => Event::Html("</p>".into()),
                Event::Start(Tag::Link { dest_url, .. }) => {
                    pressable = is_web_link(&dest_url);
                    if !pressable {
                        return None;
                    }
                    Event::Html(format!("<a href=\"{}\">", plain(&dest_url)).into())
                }
                Event::End(TagEnd::Link) if !pressable => return None,
                // The page loads nothing from the web: a picture shows as its description.
                Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => return None,
                Event::Start(Tag::CodeBlock(kind)) => Event::Html(code_start(&kind).into()),
                Event::End(TagEnd::CodeBlock) => Event::Html("</code></pre></div>".into()),
                // Without its alignments, which would become `style` attributes.
                Event::Start(Tag::Table(_)) => Event::Html("<table class=\"Table\">".into()),
                other => other,
            })
        }),
    );
    out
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
        ];
        for text in nasty {
            for html in [markdown(text), typed(text), code(text, text)] {
                only_our_tags(&html, text);
            }
        }
        assert!(markdown("[a](https://example.com)").contains("<a href=\"https://example.com\">"));
    }

    /// Every `<` in `html` must start a tag that this file or the markdown writer makes, letter
    /// for letter; a web link may be the only one with something from outside in it.
    fn only_our_tags(html: &str, from: &str) {
        const BARE: &str = "p br hr h1 h2 h3 h4 h5 h6 ul ol li blockquote pre code em strong del \
                            thead tbody tr th td header";
        const EXACT: [&str; 4] = [
            "div class=\"CodeBlock\"",
            "span class=\"name\"",
            "button type=\"button\" class=\"Pressable Corners Tab\" data-do=\"copy\"",
            "table class=\"Table\"",
        ];
        for part in html.split('<').skip(1) {
            let tag = part.split('>').next().unwrap_or_default();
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
}
