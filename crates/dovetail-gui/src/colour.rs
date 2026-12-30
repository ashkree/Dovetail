//! Which parts of a piece of code are comments and which are the language's own words. The
//! design gives code these two colours and no more, so that they say something.

use std::sync::LazyLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

/// A longer line (bytes) leaves the whole text without colours: in one that was packed by a machine, nothing is read.
const LONGEST_LINE: usize = 1_000;

/// The languages' grammars. Reading them takes a moment, so it waits for the first code.
static GRAMMARS: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);

/// The grammars' names for what gets a colour, and for what looks like it and does not.
struct Names {
    comment: Vec<Scope>,
    word: Vec<Scope>,
    sign: Vec<Scope>,
    string: Vec<Scope>,
}

static NAMES: LazyLock<Names> = LazyLock::new(|| {
    let scopes = |names: &[&str]| names.iter().filter_map(|n| Scope::new(n).ok()).collect();
    Names {
        comment: scopes(&["comment"]),
        word: scopes(&["keyword", "storage", "constant.language"]),
        sign: scopes(&["keyword.operator"]),
        string: scopes(&["string"]),
    }
});

/// What a part of the code is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Neither of the others.
    Plain,
    /// A comment.
    Comment,
    /// A word of the language, such as `fn`.
    Word,
}

/// `text` in parts, which make up all of it. `language`: a name such as `rust`, or a file
/// ending. One that is not known has one part, and so has a text of more than `most` bytes.
pub fn pieces<'a>(language: &str, text: &'a str, most: usize) -> Vec<(Kind, &'a str)> {
    let long = text.len() > most || text.lines().any(|l| l.len() > LONGEST_LINE);
    match grammar(language).filter(|_| !long) {
        Some(grammar) => parse(grammar, text),
        None => vec![(Kind::Plain, text)],
    }
}

fn grammar(language: &str) -> Option<&'static SyntaxReference> {
    // Some write more after the name: `rust,ignore`, `js title="x"`.
    let end = |c: char| c == ',' || c == '{' || c.is_whitespace();
    let name = language.split(end).next().filter(|n| !n.is_empty())?;
    let name = match name.to_ascii_lowercase().as_str() {
        // These come without a grammar of their own.
        "ts" | "tsx" | "jsx" | "mjs" | "cjs" | "typescript" => "js".to_owned(),
        "jsonc" | "json5" => "json".to_owned(),
        "shell" | "console" | "zsh" => "sh".to_owned(),
        other => other.to_owned(),
    };
    GRAMMARS.find_syntax_by_token(&name)
}

fn parse<'a>(grammar: &SyntaxReference, text: &'a str) -> Vec<(Kind, &'a str)> {
    let mut state = ParseState::new(grammar);
    let mut scopes = ScopeStack::new();
    let mut out: Vec<(Kind, &str)> = Vec::new();
    // Where the last part starts, in `text`: parts of one kind become one.
    let (mut from, mut kind) = (0, Kind::Plain);
    let mut start = 0;
    for line in LinesWithEndings::from(text) {
        // A grammar that fails leaves the rest without colours.
        let Ok(changes) = state.parse_line(line, &GRAMMARS) else {
            break;
        };
        for (at, change) in changes {
            if scopes.apply(&change).is_err() {
                break;
            }
            let (at, now) = (start + at, kind_of(&scopes));
            if now != kind {
                out.extend(
                    text.get(from..at)
                        .filter(|t| !t.is_empty())
                        .map(|t| (kind, t)),
                );
                (from, kind) = (at, now);
            }
        }
        start += line.len();
    }
    out.extend(
        text.get(from..)
            .filter(|t| !t.is_empty())
            .map(|t| (kind, t)),
    );
    out
}

/// What the innermost scopes say.
fn kind_of(scopes: &ScopeStack) -> Kind {
    let mut kind = Kind::Plain;
    for scope in scopes.as_slice() {
        let is = |names: &[Scope]| names.iter().any(|name| name.is_prefix_of(*scope));
        if is(&NAMES.comment) {
            return Kind::Comment;
        }
        // `${...}` inside a string is code again, but the string itself is not.
        if is(&NAMES.word) && !is(&NAMES.sign) {
            kind = Kind::Word;
        } else if is(&NAMES.string) {
            kind = Kind::Plain;
        }
    }
    kind
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the grammar says, the code is all there and in order.
    #[test]
    fn colours_never_change_the_code() {
        let code = "/* é\n */ fn f() -> u8 { \"fn // é\"; 1 } // ünd\n\tlet x = '\n";
        for language in ["rust", "tsx", "py", "sh", "html", "yaml", "nothing", ""] {
            let parts = pieces(language, code, 1000);
            assert_eq!(
                parts.iter().map(|p| p.1).collect::<String>(),
                code,
                "{language}"
            );
        }
        let parts = pieces("rust,ignore", code, 1000);
        assert!(parts.contains(&(Kind::Comment, "/* é\n */")), "{parts:?}");
        assert!(parts.contains(&(Kind::Word, "fn")), "{parts:?}");
    }
}
