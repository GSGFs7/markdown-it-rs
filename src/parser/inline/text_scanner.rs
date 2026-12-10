//! Skip text characters for text token, place those to pending buffer
//! and increment current pos
//!
use regex::{self, Regex};

use crate::MarkdownIt;
use crate::document::NodeId;
use crate::parser::inline::{InlineRule, InlineState};

pub(super) fn add(md: &mut MarkdownIt) {
    md.inline.add_rule::<TextScanner>().before_all();
}

#[derive(Debug)]
pub(crate) enum TextScannerImpl {
    /// A wildcard rule must get a chance at every character.
    Disabled,
    SkipAscii(Box<[bool; 256]>),
    SkipRegex(Regex),
}

impl TextScannerImpl {
    pub(in crate::parser::inline) fn compile(mut markers: Vec<char>) -> Self {
        // Resolve this once per configuration, not through a hash lookup on
        // every text scan. Dynamic registration invalidates the scanner cache.
        if markers.contains(&'\0') {
            return Self::Disabled;
        }

        if markers.iter().all(|marker| marker.is_ascii()) {
            // A full byte table keeps non-ASCII bytes unmarked and lets the
            // scan use the byte directly as an index.
            let mut set = Box::new([false; 256]);
            for marker in markers {
                set[marker as usize] = true;
            }
            return Self::SkipAscii(set);
        }

        markers.sort_unstable();
        markers.dedup();
        let escaped = markers
            .into_iter()
            .map(|marker| regex::escape(&marker.to_string()))
            .collect::<String>();
        Self::SkipRegex(Regex::new(&format!("^[^{escaped}]+")).unwrap())
    }

    #[inline]
    pub(in crate::parser::inline) fn find(&self, source: &str) -> usize {
        match self {
            Self::Disabled => 0,
            Self::SkipAscii(markers) => {
                // Keep short runs in the caller; the tail loop is out of line
                // but scans four bytes per iteration. Retune with
                // `benchmarks/benches/text_scanner.rs`.
                const INLINE_BYTES: usize = 32;
                let (head, tail) = source.as_bytes().split_at(source.len().min(INLINE_BYTES));
                if let Some(index) = head.iter().position(|&byte| markers[usize::from(byte)]) {
                    index
                } else if tail.is_empty() {
                    source.len()
                } else {
                    head.len() + find_ascii_tail(markers, tail)
                }
            }
            Self::SkipRegex(regex) => find_regex(regex, source),
        }
    }
}

// Keep short spans in the caller. For long spans, check four bytes per loop
// iteration and find the exact position only in the first matching group.
#[inline(never)]
fn find_ascii_tail(markers: &[bool; 256], source: &[u8]) -> usize {
    let (groups, tail) = source.as_chunks::<4>();
    for (index, &[a, b, c, d]) in groups.iter().enumerate() {
        let matches = [a, b, c, d].map(|byte| markers[usize::from(byte)]);
        if matches[0] | matches[1] | matches[2] | matches[3] {
            return index * 4 + matches.into_iter().position(|matched| matched).unwrap();
        }
    }
    groups.len() * 4
        + tail
            .iter()
            .position(|&byte| markers[usize::from(byte)])
            .unwrap_or(tail.len())
}

#[inline(never)]
fn find_regex(regex: &Regex, source: &str) -> usize {
    regex.find(source).map_or(0, |capture| capture.end())
}

/// Rule to skip pure text
/// '{}$%@~+=:' reserved for extensions
///
/// !, ", #, $, %, &, ', (, ), *, +, ,, -, ., /, :, ;, <, =, >, ?, @, [, \, ], ^, _, `, {, |, }, or ~
///
/// !!!! Don't confuse with "Markdown ASCII Punctuation" chars
/// <http://spec.commonmark.org/0.15/#ascii-punctuation-character>
///
pub struct TextScanner;

impl InlineRule for TextScanner {
    const MARKER: char = '\0';
    const NAMES: &'static [&'static str] = &["text"];

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let len = state.ruleset.text_scanner().find(state.remaining());
        if len == 0 {
            return None;
        }

        state.push_text(state.pos, state.pos + len);
        Some((None, len))
    }
}

#[cfg(test)]
mod tests {
    use super::TextScannerImpl;

    #[test]
    fn regex_compiles_each_marker_once() {
        let TextScannerImpl::SkipRegex(regex) =
            TextScannerImpl::compile(vec!['雪', '日', '%', '雪', '%'])
        else {
            panic!("expected the Unicode regex scanner");
        };

        assert_eq!(regex.as_str(), "^[^%日雪]+");
    }
}
