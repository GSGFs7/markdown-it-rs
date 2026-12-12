use std::borrow::Cow;

use super::config::InlineTargetFallback;
use crate::MarkdownIt;
use crate::common::utils::unescape_all;
use crate::links::prepare_link_destination;

#[derive(Debug)]
pub(super) struct InlineLinkTarget {
    pub(super) href: Option<String>,
    pub(super) title: Option<String>,
    pub(super) end: usize,
}

/// Result of trying the `(...)` suffix of a link candidate.
#[derive(Debug)]
pub(super) enum LinkTargetScan {
    /// A complete inline destination and optional title.
    Inline(InlineLinkTarget),
    /// No inline destination; continue looking for a reference at this offset.
    Reference { resume: usize },
    /// An inline destination was attempted but rejected without reference fallback.
    Reject,
}

pub(crate) struct ParseLinkFragmentResult {
    /// end position
    pub(crate) pos: usize,
    /// parsed result
    pub(crate) str: String,
}

pub(crate) struct ParsedLinkFragment<'a> {
    pub(crate) pos: usize,
    pub(crate) str: Cow<'a, str>,
}

/// Borrow the raw destination slice when it contains no escapes or entities.
pub(crate) fn parse_link_destination_cow(
    str: &str,
    start: usize,
    max: usize,
) -> Option<ParsedLinkFragment<'_>> {
    // All delimiters are ASCII. UTF-8 continuation bytes cannot terminate
    // either scan, even when a backslash skips just the leading byte.
    let bytes = &str.as_bytes()[start..max];
    if bytes.first() == Some(&b'<') {
        let mut pos = 1;
        let mut needs_unescape = false;
        while let Some(&byte) = bytes.get(pos) {
            match byte {
                b'\n' | b'<' => return None,
                b'>' => {
                    let raw = &str[start + 1..start + pos];
                    return Some(ParsedLinkFragment {
                        pos: start + pos + 1,
                        str: if needs_unescape {
                            unescape_all(raw)
                        } else {
                            Cow::Borrowed(raw)
                        },
                    });
                }
                b'\\' => {
                    needs_unescape = true;
                    pos += 2;
                }
                b'&' => {
                    needs_unescape = true;
                    pos += 1;
                }
                _ => pos += 1,
            }
        }
        return None;
    }

    let mut pos = 0;
    let mut level = 0u32;
    let mut needs_unescape = false;
    while let Some(&byte) = bytes.get(pos) {
        match byte {
            0..=b' ' | 0x7f => break,
            b'\\' => {
                needs_unescape = true;
                pos += 1;
                // A space still separates the title after a backslash.
                if matches!(bytes.get(pos), Some(b' ') | None) {
                    break;
                }
            }
            b'&' => needs_unescape = true,
            b'(' => {
                level += 1;
                if level > 32 {
                    return None;
                }
            }
            b')' if level == 0 => break,
            b')' => level -= 1,
            _ => {}
        }
        pos += 1;
    }
    if level != 0 {
        return None;
    }

    let raw = &str[start..start + pos];
    Some(ParsedLinkFragment {
        pos: start + pos,
        str: if needs_unescape {
            unescape_all(raw)
        } else {
            Cow::Borrowed(raw)
        },
    })
}

/// Helper function used to parse `"title"` part of the links (with `'title'` or `(title)` alternative syntax).
pub(crate) fn parse_link_title(
    str: &str,
    start: usize,
    max: usize,
) -> Option<ParseLinkFragmentResult> {
    // All delimiters are ASCII. UTF-8 continuation bytes cannot terminate the
    // scan, even when a backslash skips just the leading byte.
    let bytes = &str.as_bytes()[start..max];
    let marker = match bytes.first() {
        Some(b'"') => b'"',
        Some(b'\'') => b'\'',
        Some(b'(') => b')',
        _ => return None,
    };

    let mut pos = 1;
    let mut needs_unescape = false;
    while let Some(&byte) = bytes.get(pos) {
        match byte {
            b if b == marker => {
                let raw = &str[start + 1..start + pos];
                return Some(ParseLinkFragmentResult {
                    pos: start + pos + 1,
                    str: if needs_unescape {
                        unescape_all(raw).into_owned()
                    } else {
                        raw.to_owned()
                    },
                });
            }
            b'(' if marker == b')' => return None,
            b'\\' => {
                needs_unescape = true;
                pos += 2;
            }
            b'&' => {
                needs_unescape = true;
                pos += 1;
            }
            _ => pos += 1,
        }
    }
    None
}

// [link](  <href>  "title"  )
//        ^^ skipping these spaces
pub(super) fn skip_link_spaces(source: &str, mut pos: usize, max: usize) -> usize {
    while pos < max && matches!(source.as_bytes()[pos], b' ' | b'\t' | b'\n') {
        pos += 1;
    }
    pos
}

/// Try the suffix beginning at `start`, mirroring markdown-it's link/image
/// target fallback decision.
pub(super) fn scan_link_target(
    md: &MarkdownIt,
    source: &str,
    start: usize,
    max: usize,
    fallback: InlineTargetFallback,
) -> LinkTargetScan {
    if !source.get(start..max).is_some_and(|s| s.starts_with('(')) {
        return LinkTargetScan::Reference { resume: start };
    }

    // [link](  <href>  "title"  )
    //        ^^ skipping these spaces
    let target_start = skip_link_spaces(source, start + 1, max);
    if target_start >= max {
        // An opening parenthesis followed only by spaces cannot resolve a reference.
        return LinkTargetScan::Reject;
    }

    let (target, resume) = scan_inline_link_target(md, source, target_start, max);
    match target {
        Some(target) => LinkTargetScan::Inline(target),
        None if fallback == InlineTargetFallback::Reject => LinkTargetScan::Reject,
        None => LinkTargetScan::Reference { resume },
    }
}

/// Attempt an inline destination/title and return the cursor to probe for a
/// reference if the attempt fails.
pub(super) fn scan_inline_link_target(
    md: &MarkdownIt,
    source: &str,
    start: usize,
    max: usize,
) -> (Option<InlineLinkTarget>, usize) {
    let mut pos = start;
    if pos >= max {
        return (None, max);
    }

    let mut href = None;
    let mut title = None;

    // [link](  <href>  "title"  )
    //          ^^^^^^ parsing link destination
    if let Some(result) = parse_link_destination_cow(source, pos, max) {
        // An invalid destination leaves the cursor untouched so the candidate
        // can still be rejected or fall back to a reference.
        if let Some(candidate) = prepare_link_destination(md.link_formatter.as_ref(), &result.str) {
            pos = result.pos;
            href = Some(candidate);
        }

        // [link](  <href>  "title"  )
        //                ^^ skipping these spaces
        let title_separator_start = pos;
        pos = skip_link_spaces(source, pos, max);
        if pos > title_separator_start
            && let Some(result) = parse_link_title(source, pos, max)
        {
            title = Some(result.str);
            // [link](  <href>  "title"  )
            //                         ^^ skipping these spaces
            pos = skip_link_spaces(source, result.pos, max);
        }
    }

    let target = source[pos..max]
        .starts_with(')')
        .then_some(InlineLinkTarget {
            href,
            title,
            end: pos + 1,
        });
    // markdown-it advances past the failed delimiter before probing for a
    // reference at that cursor.
    let next = source[pos..max]
        .chars()
        .next()
        .map_or(pos + 1, |ch| pos + ch.len_utf8());
    (target, next)
}
