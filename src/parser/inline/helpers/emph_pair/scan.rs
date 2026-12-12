use std::cmp::min;

#[cfg(feature = "sourcemap")]
use super::cleanup::extend_text_srcmap;
use super::cleanup::merge_text_into;
use super::config::PairConfig;
use super::stack::{OpenersBottom, PendingDelimiter};
use crate::document::{Document, NodeChildren, NodeId, Text};
use crate::parser::inline::helpers::delimiters::{EmphasisSourceStart, scan_delimiter_run};
use crate::parser::inline::{InlineRule, InlineState};

pub(crate) struct EmphPairScanner<const MARKER: char, const CAN_SPLIT_WORD: bool>;

impl<const MARKER: char, const CAN_SPLIT_WORD: bool> InlineRule
    for EmphPairScanner<MARKER, CAN_SPLIT_WORD>
{
    const MARKER: char = MARKER;
    const NAMES: &'static [&'static str] = &["emph_pair"];

    fn check(_context: &mut InlineState<'_>) -> Option<usize> {
        None
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if state.remaining().chars().next()? != MARKER {
            return None;
        }

        let (src, start, end) = state.inline_ext.get::<EmphasisSourceStart>().map_or(
            (state.src.as_ref(), state.pos, state.pos_max),
            |boundary| {
                (
                    &state.src[boundary.0..state.pos_max],
                    state.pos - boundary.0,
                    state.pos_max - boundary.0,
                )
            },
        );
        let scanned = scan_delimiter_run(state.markdown_it(), src, start, end, CAN_SPLIT_WORD);
        let scanned_bytes = scanned.byte_length();

        // Avoid touching the delimiter stack for non-opening runs when no
        // prior delimiters exist. Preserve newline trailing-space handling.
        if state.delimiters.is_empty() && !MARKER.is_whitespace() && !scanned.can_open {
            state.push_text(state.pos, state.pos + scanned_bytes);
            return Some((None, scanned_bytes));
        }

        state.flush_text();

        let closer = PendingDelimiter {
            node_pos: state.nodes().len(),
            marker: MARKER,
            length: scanned.length,
            remaining: scanned.length,
            open: scanned.can_open,
            close: scanned.can_close,
            #[cfg(feature = "sourcemap")]
            srcmap: state.get_map(state.pos, state.pos + scanned_bytes),
        };

        if let Some(remaining_closer) = scan_and_match::<MARKER>(state, closer) {
            state.delimiters.push(remaining_closer);
        }
        Some((None, scanned_bytes))
    }
}

/// Match `closer` against the off-AST delimiter stack, nesting any matched
/// content under the new pair node. Returns `Some(closer)` if unmatched
/// delimiters remain.
fn scan_and_match<const MARKER: char>(
    state: &mut InlineState<'_>,
    mut closer: PendingDelimiter,
) -> Option<PendingDelimiter> {
    if state.delimiters.is_empty() || !closer.close {
        return Some(closer);
    }

    // Lower bounds from previous failed searches, cached per marker, length
    // class, and whether the closer can also open.
    // https://github.com/commonmark/cmark/commit/34250e12ccebdc6372b8b49c44fab57c72443460
    let length_class = if matches!(MARKER, '*' | '_') {
        closer.length % 3
    } else {
        min(closer.length, 3) - 1
    };
    let openers_parameter = (closer.open as usize) * 3 + length_class;
    let min_opener_idx = state
        .inline_ext
        .get::<OpenersBottom>()
        .map_or(0, |openers| openers.get(MARKER, openers_parameter));

    // Snapshot factories to avoid repeated extension lookups.
    let fns = state
        .markdown_it()
        .ext
        .get::<PairConfig<MARKER>>()
        .unwrap()
        .fns
        .clone();

    let closer_node_pos = closer.node_pos;
    // Skip a trailing delimiter that has no nodes between it and `closer`.
    let scan_end = if state
        .delimiters
        .as_slice()
        .last()
        .is_some_and(|last| last.node_pos == closer_node_pos)
    {
        state.delimiters.len() - 1
    } else {
        state.delimiters.len()
    };
    let mut idx = scan_end;
    // Earliest delimiter index removed by a match; later bounds need clamping.
    let mut removed_from: Option<usize> = None;

    while idx > min_opener_idx {
        idx -= 1;

        let mut opener = state.delimiters.as_slice()[idx];
        if opener.open && opener.marker == closer.marker && !is_odd_match(&opener, &closer) {
            while closer.remaining > 0 && opener.remaining > 0 {
                let max_marker_len = min(3, min(opener.remaining, closer.remaining));
                // No factory means no pair is registered for these lengths.
                let Some((marker_len, marker_fn)) = (1..=max_marker_len)
                    .rev()
                    .find_map(|len| fns[len - 1].as_ref().map(|f| (len, f)))
                else {
                    break;
                };

                // Materialize any inner unmatched delimiters strictly between
                // `opener` and `closer` into the matched children range.
                if state.delimiters.len() > idx + 1 {
                    let inner = state.delimiters.split_off(idx + 1);
                    let (document, nodes) = state.document_and_nodes_mut();
                    materialize_delimiters(document, nodes, opener.node_pos, inner.as_slice());
                    removed_from = Some(removed_from.map_or(idx + 1, |e| e.min(idx + 1)));
                }

                closer.remaining -= marker_len;
                opener.remaining -= marker_len;

                let new_token = marker_fn.create(state.document);
                let children = state.split_off_nodes(opener.node_pos);
                state.document.attach_children(new_token, children);

                #[cfg(feature = "sourcemap")]
                update_pair_sourcemaps(
                    state.document,
                    &mut opener.srcmap,
                    &mut closer.srcmap,
                    new_token,
                    marker_len * MARKER.len_utf8(),
                );

                state.push_node(new_token);
                removed_from = Some(removed_from.map_or(idx, |e| e.min(idx)));
            }

            if opener.remaining == 0 {
                let popped = state.delimiters.pop();
                debug_assert!(popped.is_some() && state.delimiters.len() == idx);
            } else {
                state.delimiters.as_mut_slice()[idx] = opener;
            }

            if closer.remaining == 0 {
                break;
            }
        }
    }

    if let Some(removed_from) = removed_from {
        if let Some(openers) = state.inline_ext.get_mut::<OpenersBottom>() {
            openers.rebase_after_removal(removed_from);
        }
    } else {
        // Cache the failure bound to keep the scan linear.
        // https://github.com/commonmark/cmark/issues/178#issuecomment-270417442
        state
            .inline_ext
            .get_or_insert_default::<OpenersBottom>()
            .set(MARKER, openers_parameter, scan_end);
    }

    if closer.remaining > 0 {
        closer.node_pos = state.nodes().len();
        Some(closer)
    } else {
        None
    }
}

fn is_odd_match(opener: &PendingDelimiter, closer: &PendingDelimiter) -> bool {
    // The rule of three applies only to CommonMark `*`/`_` emphasis.
    if !matches!(opener.marker, '*' | '_') {
        return false;
    }

    // If either delimiter can both open and close, their combined run length
    // must not be a multiple of 3 unless both lengths are.
    let adjacent = opener.close || closer.open;
    let both_multiples = opener.length.is_multiple_of(3) && closer.length.is_multiple_of(3);
    adjacent && (opener.length + closer.length).is_multiple_of(3) && !both_multiples
}

/// Convert any leftover unmatched delimiters at the end of an inline session
/// into merged `Text` nodes before finish callbacks observe `state.nodes()`.
#[cold]
#[inline(never)]
pub(in crate::parser::inline) fn flush_unmatched_delimiters(state: &mut InlineState<'_>) {
    let (document, nodes, delimiters) = state.take_delimiters_and_nodes_mut();
    if !delimiters.is_empty() {
        materialize_delimiters(document, nodes, 0, delimiters.as_slice());
    }
}

/// Materialize sorted unmatched `delims` (all having `node_pos >= start_pos`)
/// into `nodes[start_pos..]`, merging adjacent `Text` fragments in place.
pub(super) fn materialize_delimiters(
    document: &mut Document,
    nodes: &mut NodeChildren,
    start_pos: usize,
    delims: &[PendingDelimiter],
) {
    if delims.is_empty() {
        return;
    }

    // Fast path: single trailing delimiter appended onto an existing trailing Text node.
    if delims.len() == 1 && delims[0].node_pos == nodes.len() {
        let d = delims[0];
        if d.node_pos > start_pos {
            let prev = nodes[d.node_pos - 1];
            if document.node(prev).is::<Text>() {
                append_delimiter_to_text(document, prev, d);
                return;
            }
        }
        nodes.push(create_delimiter_text(document, d));
        return;
    }

    let tail = nodes.split_off(start_pos);
    let tail_slice = tail.as_slice();
    let mut prev_text: Option<NodeId> = None;
    let mut delim_idx = 0;

    for i in 0..=tail_slice.len() {
        let pos = start_pos + i;
        while delim_idx < delims.len() && delims[delim_idx].node_pos == pos {
            let d = delims[delim_idx];
            delim_idx += 1;
            if let Some(prev) = prev_text {
                append_delimiter_to_text(document, prev, d);
            } else {
                let text = create_delimiter_text(document, d);
                nodes.push(text);
                prev_text = Some(text);
            }
        }

        if i < tail_slice.len() {
            let id = tail_slice[i];
            if document.node(id).is::<Text>() {
                if let Some(prev) = prev_text {
                    merge_text_into(document, prev, id);
                } else if document.text(id).unwrap().is_empty() {
                    document.discard_node(id);
                } else {
                    nodes.push(id);
                    prev_text = Some(id);
                }
            } else {
                nodes.push(id);
                prev_text = None;
            }
        }
    }
    debug_assert_eq!(delim_idx, delims.len());
}

fn append_delimiter_to_text(document: &mut Document, target: NodeId, d: PendingDelimiter) {
    let content = document.value_mut::<Text>(target).unwrap().content_mut();
    d.append_to(content);
    #[cfg(feature = "sourcemap")]
    extend_text_srcmap(document, target, d.srcmap);
}

fn create_delimiter_text(document: &mut Document, d: PendingDelimiter) -> NodeId {
    let text = document.create_node(d.into_text());
    #[cfg(feature = "sourcemap")]
    document.node_mut(text).set_srcmap(d.srcmap);
    text
}

#[cfg(feature = "sourcemap")]
pub(super) fn update_pair_sourcemaps(
    document: &mut Document,
    opener_map: &mut Option<crate::common::sourcemap::SourcePos>,
    closer_map: &mut Option<crate::common::sourcemap::SourcePos>,
    pair: NodeId,
    mark_bytes: usize,
) {
    let (Some(open_pos), Some(close_pos)) = (*opener_map, *closer_map) else {
        return;
    };
    let (open_start, open_end) = open_pos.get_byte_offsets();
    let (close_start, close_end) = close_pos.get_byte_offsets();
    // Skip invalid or overflowing source-map hints instead of panicking.
    let Some((open_marker_end, close_marker_start)) = open_end
        .checked_sub(mark_bytes)
        .zip(close_start.checked_add(mark_bytes))
    else {
        return;
    };
    let ranges = [
        (open_start, open_marker_end),
        (close_marker_start, close_end),
        (open_marker_end, close_marker_start),
    ];
    let source_len = document.source_len();
    if ranges
        .iter()
        .any(|&(start, end)| start > end || end > source_len)
    {
        return;
    }
    *opener_map = Some(crate::common::sourcemap::SourcePos::new(
        open_start,
        open_marker_end,
    ));
    *closer_map = Some(crate::common::sourcemap::SourcePos::new(
        close_marker_start,
        close_end,
    ));
    document
        .node_mut(pair)
        .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(
            open_marker_end,
            close_marker_start,
        )));
}
