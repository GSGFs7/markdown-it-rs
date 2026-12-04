//! Inline-level `.rst` syntax rules.

pub mod emphasis;
pub mod escape;
pub mod literal;
pub mod role_or_ref;

use markdown_it::MarkdownIt;

/// Register all built-in `.rst` inline rules and renderers.
pub fn add(md: &mut MarkdownIt) {
    escape::add(md);
    literal::add(md);
    role_or_ref::add(md);
    emphasis::add(md);
}

/// Whether `ch` may legally precede an `.rst` inline opening delimiter.
pub(crate) fn is_valid_start_before(ch: Option<char>) -> bool {
    match ch {
        None => true,
        Some(c) => {
            c.is_whitespace() || matches!(c, '(' | '[' | '{' | '<' | '-' | '/' | ':' | '\'' | '"')
        }
    }
}

/// Whether `ch` may legally follow an `.rst` inline closing delimiter.
pub(crate) fn is_valid_end_after(ch: Option<char>) -> bool {
    match ch {
        None => true,
        Some(c) => {
            c.is_whitespace()
                || matches!(
                    c,
                    '-' | '.'
                        | ','
                        | ':'
                        | ';'
                        | '!'
                        | '?'
                        | '\\'
                        | '/'
                        | ')'
                        | ']'
                        | '}'
                        | '>'
                        | '\''
                        | '"'
                )
        }
    }
}

/// Unescape `.rst` backslash sequences inside a literal/interpreted/emphasis span.
pub(crate) fn unescape_rst(src: &str) -> String {
    if !src.contains('\\') {
        return src.to_owned();
    }
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek().copied() {
                // `\ ` is the `.rst` zero-width character-level separator.
                Some(' ') => {
                    chars.next();
                }
                Some(next) => {
                    chars.next();
                    out.push(next);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}
