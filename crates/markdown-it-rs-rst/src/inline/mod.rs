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

/// Whether `ch` may legally precede an `.rst` inline opening delimiter
/// (whitespace, ASCII or Unicode opening punctuation, quotes, dashes, `/`, `:`).
pub(crate) fn is_valid_start_before(ch: Option<char>) -> bool {
    match ch {
        None => true,
        Some(c) => {
            c.is_whitespace()
                || matches!(
                    c,
                    '(' | '['
                        | '{'
                        | '<'
                        | '-'
                        | '/'
                        | ':'
                        | '\''
                        | '"'
                        | '\u{00A1}' // ¡
                        | '\u{00AB}' // «
                        | '\u{00BF}' // ¿
                        | '\u{2010}'
                        ..='\u{2015}' // hyphens & dashes
                        | '\u{2018}' // ‘
                        | '\u{201A}' // ‚
                        | '\u{201C}' // “
                        | '\u{201E}' // „
                        | '\u{2039}' // ‹
                        | '\u{2212}' // −
                        | '\u{3001}' // 、
                        | '\u{3002}' // 。
                        | '\u{3008}' // 〈
                        | '\u{300A}' // 《
                        | '\u{300C}' // 「
                        | '\u{300E}' // 『
                        | '\u{3010}' // 【
                        | '\u{3014}' // 〔
                        | '\u{3016}' // 〖
                        | '\u{3018}' // 〘
                        | '\u{301A}' // 〚
                        | '\u{301D}' // 〝
                        | '\u{FF08}' // （
                        | '\u{FF0C}' // ，
                        | '\u{FF0D}' // －
                        | '\u{FF0F}' // ／
                        | '\u{FF1A}' // ：
                        | '\u{FF1C}' // ＜
                        | '\u{FF3B}' // ［
                        | '\u{FF5B}' // ｛
                )
        }
    }
}

/// Whether `ch` may legally follow an `.rst` inline closing delimiter
/// (whitespace, ASCII or Unicode closing/terminal punctuation, quotes, dashes, `/`, `\`).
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
                        | '\u{00B7}' // ·
                        | '\u{00BB}' // »
                        | '\u{2010}'
                        ..='\u{2015}' // hyphens & dashes
                        | '\u{2019}' // ’
                        | '\u{201D}' // ”
                        | '\u{2026}' // …
                        | '\u{203A}' // ›
                        | '\u{2212}' // −
                        | '\u{3001}' // 、
                        | '\u{3002}' // 。
                        | '\u{3009}' // 〉
                        | '\u{300B}' // 》
                        | '\u{300D}' // 」
                        | '\u{300F}' // 』
                        | '\u{3011}' // 】
                        | '\u{3015}' // 〕
                        | '\u{3017}' // 〗
                        | '\u{3019}' // 〙
                        | '\u{301B}' // 〛
                        | '\u{301E}' // 〞
                        | '\u{301F}' // 〟
                        | '\u{FF01}' // ！
                        | '\u{FF09}' // ）
                        | '\u{FF0C}' // ，
                        | '\u{FF0D}' // －
                        | '\u{FF0E}' // ．
                        | '\u{FF1A}' // ：
                        | '\u{FF1B}' // ；
                        | '\u{FF1E}' // ＞
                        | '\u{FF1F}' // ？
                        | '\u{FF3D}' // ］
                        | '\u{FF5D}' // ｝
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
