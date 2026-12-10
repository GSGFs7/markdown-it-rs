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
        let escaped = markers
            .into_iter()
            .map(|marker| regex::escape(&marker.to_string()))
            .collect::<String>();
        Self::SkipRegex(Regex::new(&format!("^[^{escaped}]+")).unwrap())
    }

    #[inline(always)]
    pub(in crate::parser::inline) fn find(&self, source: &str) -> usize {
        match self {
            Self::Disabled => 0,
            Self::SkipAscii(markers) => source
                .as_bytes()
                .iter()
                .position(|&byte| markers[usize::from(byte)])
                .unwrap_or(source.len()),
            Self::SkipRegex(regex) => find_regex(regex, source),
        }
    }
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
        let len = state
            .markdown_it()
            .inline
            .text_scanner()
            .find(state.remaining());
        if len == 0 {
            return None;
        }

        state.push_text(state.pos, state.pos + len);
        Some((None, len))
    }
}
