//! `.rst` non-nested emphasis (`*em*`) and strong emphasis (`**strong**`).

use markdown_it::MarkdownIt;
use markdown_it::document::{NodeId, Text};
use markdown_it::parser::inline::{InlineRule, InlineState};

use super::{is_valid_end_after, is_valid_start_before, unescape_rst};
use crate::render_util::{InlineTagRenderer, PlainTextInlineRenderer};

/// `.rst` emphasis (`<em>`).
#[derive(Debug, Clone)]
pub struct Emphasis;

/// `.rst` strong emphasis (`<strong>`).
#[derive(Debug, Clone)]
pub struct Strong;

/// Inline rule matching `**strong**` and `*emphasis*`.
pub struct EmphasisScanner;

fn scan_delimited<'a>(rem: &'a str, marker: &str) -> Option<(&'a str, usize)> {
    let rest = rem.strip_prefix(marker)?;
    let first = rest.chars().next()?;
    if first.is_whitespace() || (marker == "*" && first == '*') {
        return None;
    }

    let bytes = rest.as_bytes();
    let mlen = marker.len();
    let mut i = 0;
    while i + mlen <= bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next_len = rest[i + 1..].chars().next().map_or(1, char::len_utf8);
            i += 1 + next_len;
            continue;
        }
        if rest[i..].starts_with(marker) {
            let body = &rest[..i];
            let after = &rest[i + mlen..];
            if !body.is_empty()
                && !body.chars().next_back().is_some_and(char::is_whitespace)
                && is_valid_end_after(after.chars().next())
            {
                return Some((body, mlen + i + mlen));
            }
        }
        let step = rest[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
    }
    None
}

impl InlineRule for EmphasisScanner {
    const MARKER: char = '*';
    const NAMES: &'static [&'static str] = &["rst_emphasis"];

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        let rem = state.remaining();
        scan_delimited(rem, "**")
            .or_else(|| scan_delimited(rem, "*"))
            .map(|(_, len)| len)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        let rem = state.remaining();
        let (is_strong, body, len) = if let Some((body, len)) = scan_delimited(rem, "**") {
            (true, body.to_owned(), len)
        } else {
            let (body, len) = scan_delimited(rem, "*")?;
            (false, body.to_owned(), len)
        };

        let text = state.document.create_node(Text::new(unescape_rst(&body)));
        let node = if is_strong {
            state.document.create_node(Strong)
        } else {
            state.document.create_node(Emphasis)
        };
        state.document.push_child(node, text);
        Some((Some(node), len))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.inline.add_rule::<EmphasisScanner>();
    md.add_renderer::<Emphasis, _>("html", InlineTagRenderer("em"));
    md.add_renderer::<Emphasis, _>("text", PlainTextInlineRenderer);
    md.add_renderer::<Strong, _>("html", InlineTagRenderer("strong"));
    md.add_renderer::<Strong, _>("text", PlainTextInlineRenderer);
}
