//! `.rst` backslash escapes (including zero-width `\ `).

use markdown_it::MarkdownIt;
use markdown_it::document::{NodeId, TextSpecial};
use markdown_it::parser::inline::{InlineRule, InlineState};

/// Inline rule for `.rst` backslash escapes.
pub struct EscapeScanner;

fn scan_escape(rem: &str) -> Option<(Option<char>, usize)> {
    let mut chars = rem.chars();
    if chars.next() != Some('\\') {
        return None;
    }
    let next = chars.next()?;
    let len = 1 + next.len_utf8();
    if next == ' ' {
        // `\ ` disappears completely (used for character-level inline markup).
        return Some((None, len));
    }
    if next.is_ascii_punctuation() {
        return Some((Some(next), len));
    }
    None
}

impl InlineRule for EscapeScanner {
    const MARKER: char = '\\';
    const NAMES: &'static [&'static str] = &["rst_escape"];

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        scan_escape(state.remaining()).map(|(_, len)| len)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let (escaped, len) = scan_escape(state.remaining())?;
        let Some(ch) = escaped else {
            return Some((None, len));
        };
        let raw = state.remaining()[..len].to_owned();
        let node = state
            .document
            .create_node(TextSpecial::new(ch.to_string(), raw, "rst_escape"));
        Some((Some(node), len))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.inline.add_rule::<EscapeScanner>();
}
