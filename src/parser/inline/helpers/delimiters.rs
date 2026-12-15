//! Emphasis delimiter classification and its configurable policy.

use crate::MarkdownIt;
use crate::common::utils::{is_markdown_whitespace, is_punct_char};

#[derive(Debug, Clone, Copy)]
/// Classification of one emphasis delimiter run.
pub(crate) struct DelimiterRun {
    /// Starting marker character.
    pub(crate) marker: char,

    /// Boolean flag that determines if this delimiter could open an emphasis.
    pub(crate) can_open: bool,

    /// Boolean flag that determines if this delimiter could open an emphasis.
    pub(crate) can_close: bool,

    /// Total length of scanned delimiters.
    pub(crate) length: usize,
}

impl DelimiterRun {
    pub(crate) fn byte_length(&self) -> usize {
        self.length * self.marker.len_utf8()
    }
}

type DelimiterScanner =
    fn(src: &str, start: usize, pos_max: usize, can_split_word: bool) -> DelimiterRun;

#[derive(Debug)]
struct DelimiterScannerConfig(DelimiterScanner);

/// Marks a child session whose `pos_min` starts an independent emphasis label;
/// offsets and source maps stay in parent coordinates. A ZST to avoid allocation.
#[derive(Debug)]
pub(super) struct EmphasisSourceBoundary;

fn scan_delims_default(
    src: &str,
    start: usize,
    pos_max: usize,
    can_split_word: bool,
) -> DelimiterRun {
    let mut left_flanking = true;
    let mut right_flanking = true;

    let last_char = if start > 0 {
        src[..start].chars().next_back().unwrap()
    } else {
        // treat beginning of the line as a whitespace
        ' '
    };

    let run = &src[start..pos_max];
    let mut chars = run.chars();
    let marker = chars.next().unwrap();

    let (count, next_char) = if marker.is_ascii() {
        let marker = marker as u8;
        let count = run.as_bytes()[1..]
            .iter()
            .position(|&byte| byte != marker)
            .map_or(run.len(), |offset| offset + 1);
        (count, run[count..].chars().next().unwrap_or(' '))
    } else {
        let mut count = 1;
        let next_char = loop {
            match chars.next() {
                Some(c) if c == marker => count += 1,
                Some(c) => break c,
                None => break ' ',
            }
        };
        (count, next_char)
    };

    let is_last_punct_char = last_char.is_ascii_punctuation() || is_punct_char(last_char);
    let is_next_punct_char = next_char.is_ascii_punctuation() || is_punct_char(next_char);

    let is_last_whitespace = is_markdown_whitespace(last_char);
    let is_next_whitespace = is_markdown_whitespace(next_char);

    #[allow(clippy::collapsible_if)]
    if is_next_whitespace {
        left_flanking = false;
    } else if is_next_punct_char {
        if !(is_last_whitespace || is_last_punct_char) {
            left_flanking = false;
        }
    }

    #[allow(clippy::collapsible_if)]
    if is_last_whitespace {
        right_flanking = false;
    } else if is_last_punct_char {
        if !(is_next_whitespace || is_next_punct_char) {
            right_flanking = false;
        }
    }

    let (can_open, can_close) = if !can_split_word {
        (
            left_flanking && (!right_flanking || is_last_punct_char),
            right_flanking && (!left_flanking || is_next_punct_char),
        )
    } else {
        (left_flanking, right_flanking)
    };

    DelimiterRun {
        marker,
        can_open,
        can_close,
        length: count,
    }
}

pub(crate) fn scan_delimiter_run(
    md: &MarkdownIt,
    src: &str,
    start: usize,
    pos_max: usize,
    can_split_word: bool,
) -> DelimiterRun {
    debug_assert!(start < pos_max);
    debug_assert!(src.is_char_boundary(start));
    debug_assert!(src.is_char_boundary(pos_max));

    if let Some(config) = md.ext.get::<DelimiterScannerConfig>() {
        return config.0(src, start, pos_max, can_split_word);
    }

    scan_delims_default(src, start, pos_max, can_split_word)
}

/// custom delimiter scanner
/// provider for `cjk_friendly` plugin. will not be made public for the time being.
pub(crate) fn set_delimiter_scanner(md: &mut MarkdownIt, scanner: DelimiterScanner) {
    md.ext.insert(DelimiterScannerConfig(scanner));
}
