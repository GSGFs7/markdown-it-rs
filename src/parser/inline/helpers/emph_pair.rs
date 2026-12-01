//! Internal helper for fixed-length paired delimiters such as `*emphasis*` and
//! `~~strikethrough~~`.
//!
//! External plugins should use [`PluginSpec::inline_pair`](crate::plugin::PluginSpec::inline_pair).
//! Internally, register a pair with [`add_with`] or [`add_with_factory`]:
//! - `MARKER`: delimiter character
//! - `LENGTH`: delimiter length (1–3)
//! - `CAN_SPLIT_WORD`: allow pairs inside words (e.g. `foo*bar*baz` vs `foo_bar_baz`)
//!
//! These rules run after most inline rules, so `` *foo`bar*baz` `` parses as
//! `*foo<code>bar*baz</code>`.

use std::cmp::min;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::MarkdownIt;
use crate::document::{Document, NodeChildren, NodeId, Text};
use crate::parser::core::{CoreRule, CoreState};
use crate::parser::inline::{InlineParserRule, InlineRule, InlineState};

// --- pub ---

pub(crate) fn add_with<const MARKER: char, const LENGTH: u8, const CAN_SPLIT_WORD: bool>(
    md: &mut MarkdownIt,
    f: fn(&mut Document) -> NodeId,
) {
    register::<MARKER, LENGTH, CAN_SPLIT_WORD>(md, PairFactory::Static(f));
}

/// Like [`add_with`], but accepts a factory that may capture configuration.
///
/// All lengths of a marker must agree on `CAN_SPLIT_WORD`. Captured factories
/// cannot replace an already registered length.
pub(crate) fn add_with_factory<const MARKER: char, const LENGTH: u8, const CAN_SPLIT_WORD: bool>(
    md: &mut MarkdownIt,
    factory: impl Fn(&mut Document) -> NodeId + Send + Sync + 'static,
) {
    register::<MARKER, LENGTH, CAN_SPLIT_WORD>(md, PairFactory::Captured(Arc::new(factory)));
}

// --- inner ---

type NodeIdFn = fn(&mut Document) -> NodeId;

#[derive(Clone)]
enum PairFactory {
    Static(NodeIdFn),
    Captured(Arc<dyn Fn(&mut Document) -> NodeId + Send + Sync>),
}

impl PairFactory {
    fn create(&self, document: &mut Document) -> NodeId {
        match self {
            Self::Static(f) => f(document),
            Self::Captured(f) => f(document),
        }
    }
}

impl fmt::Debug for PairFactory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Static(_) => "Static",
            Self::Captured(_) => "Captured",
        })
    }
}

#[derive(Debug, Default)]
struct PairConfig<const MARKER: char> {
    can_split_word: Option<bool>,
    fns: [Option<PairFactory>; 3],
}

/// Snapshot of current registrations, used to validate a batch before installing rules.
#[derive(Debug, Default)]
pub(crate) struct PairRegistration {
    can_split_word: Option<bool>,
    occupied: u8,
}

impl PairRegistration {
    pub(crate) fn claim(&mut self, marker: char, length: u8, split: bool) {
        assert!(
            (1..=3).contains(&length),
            "emph_pair marker length must be 1, 2 or 3"
        );

        if let Some(existing) = self.can_split_word {
            assert_eq!(
                existing, split,
                "inline pairs using marker {marker:?}: can_split_word must agree"
            );
        }

        let bit = 1 << (length - 1);
        assert!(
            self.occupied & bit == 0,
            "inline pair marker {marker:?} length {length} is already registered"
        );

        self.can_split_word = Some(split);
        self.occupied |= bit;
    }
}

pub(crate) fn registration<const MARKER: char>(md: &MarkdownIt) -> PairRegistration {
    let Some(config) = md.ext.get::<PairConfig<MARKER>>() else {
        return PairRegistration::default();
    };

    PairRegistration {
        can_split_word: config.can_split_word,
        occupied: config
            .fns
            .iter()
            .enumerate()
            .fold(0, |mask, (index, f)| mask | ((f.is_some() as u8) << index)),
    }
}

fn register<const MARKER: char, const LENGTH: u8, const CAN_SPLIT_WORD: bool>(
    md: &mut MarkdownIt,
    factory: PairFactory,
) {
    assert!(
        (1..=3).contains(&LENGTH),
        "emph_pair marker length must be 1, 2 or 3"
    );

    let index = LENGTH as usize - 1;
    let mut claim = registration::<MARKER>(md);
    // Keep add_with's behavior of replacing an existing static factory.
    if matches!(factory, PairFactory::Static(_))
        && md
            .ext
            .get::<PairConfig<MARKER>>()
            .is_some_and(|config| matches!(config.fns[index], Some(PairFactory::Static(_))))
    {
        claim.occupied &= !(1 << index);
    }
    claim.claim(MARKER, LENGTH, CAN_SPLIT_WORD);

    if !md.has_rule::<EmphasisCleanup>() {
        md.add_rule::<EmphasisCleanup>()
            .after::<InlineParserRule>()
            .before_named("linkify")
            .before_named("extra::typographer")
            .before_named("smartquotes")
            .before_all();
    }

    let config = md.ext.get_or_insert_default::<PairConfig<MARKER>>();
    let needs_scanner = config.can_split_word.is_none();
    config.can_split_word = Some(CAN_SPLIT_WORD);
    config.fns[index] = Some(factory);
    if needs_scanner {
        let builder = md
            .inline
            .add_pair_probe_reusable_rule::<EmphPairScanner<MARKER, CAN_SPLIT_WORD>>();
        if MARKER == '*' || MARKER == '_' {
            builder.alias_named("emphasis");
        } else if MARKER == '~' {
            builder.alias_named("strikethrough");
        }
    }
}

// --- scanner ---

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

        let (src, start, end) = state
            .inline_ext
            .get::<super::delimiters::EmphasisSourceStart>()
            .map_or((state.src.as_ref(), state.pos, state.pos_max), |boundary| {
                (
                    &state.src[boundary.0..state.pos_max],
                    state.pos - boundary.0,
                    state.pos_max - boundary.0,
                )
            });
        let scanned = super::delimiters::scan_delimiter_run(
            state.markdown_it(),
            src,
            start,
            end,
            CAN_SPLIT_WORD,
        );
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

#[derive(Debug, Clone, Copy)]
pub(in crate::parser::inline) struct PendingDelimiter {
    node_pos: usize,
    marker: char,
    length: usize,
    remaining: usize,
    open: bool,
    close: bool,
    #[cfg(feature = "sourcemap")]
    srcmap: Option<crate::common::sourcemap::SourcePos>,
}

impl PendingDelimiter {
    fn append_to(&self, content: &mut String) {
        content.reserve(self.remaining * self.marker.len_utf8());
        for _ in 0..self.remaining {
            content.push(self.marker);
        }
    }

    fn into_text(self) -> Text {
        let mut encoded = [0; 4];
        Text::new(self.marker.encode_utf8(&mut encoded).repeat(self.remaining))
    }
}

/// Off-AST emphasis delimiter stack for one inline session.
///
/// Most emphasis runs are non-nested (depth <= 1), so inlining 0/1 entries
/// avoids heap allocations while keeping all temporary delimiters out of the AST.
#[derive(Debug, Default)]
pub(in crate::parser::inline) enum PendingDelimiters {
    #[default]
    Empty,
    One(PendingDelimiter),
    Many(Vec<PendingDelimiter>),
}

impl PendingDelimiters {
    #[inline]
    pub(in crate::parser::inline) const fn new() -> Self {
        Self::Empty
    }

    #[inline]
    pub(in crate::parser::inline) fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(_) => 1,
            Self::Many(many) => many.len(),
        }
    }

    #[inline]
    pub(in crate::parser::inline) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn as_slice(&self) -> &[PendingDelimiter] {
        match self {
            Self::Empty => &[],
            Self::One(one) => std::slice::from_ref(one),
            Self::Many(many) => many,
        }
    }

    #[inline]
    fn as_mut_slice(&mut self) -> &mut [PendingDelimiter] {
        match self {
            Self::Empty => &mut [],
            Self::One(one) => std::slice::from_mut(one),
            Self::Many(many) => many,
        }
    }

    #[inline]
    fn push(&mut self, delimiter: PendingDelimiter) {
        match self {
            Self::Empty => *self = Self::One(delimiter),
            Self::One(first) => {
                let mut vec = Vec::with_capacity(4);
                vec.push(*first);
                vec.push(delimiter);
                *self = Self::Many(vec);
            }
            Self::Many(many) => many.push(delimiter),
        }
    }

    #[inline]
    fn pop(&mut self) -> Option<PendingDelimiter> {
        match self {
            Self::Empty => None,
            Self::One(one) => {
                let one = *one;
                *self = Self::Empty;
                Some(one)
            }
            Self::Many(many) => many.pop(),
        }
    }

    #[inline]
    fn split_off(&mut self, at: usize) -> Self {
        match self {
            Self::Empty => {
                debug_assert_eq!(at, 0);
                Self::Empty
            }
            Self::One(one) => match at {
                0 => {
                    let one = *one;
                    *self = Self::Empty;
                    Self::One(one)
                }
                1 => Self::Empty,
                _ => unreachable!("delimiter split index out of bounds"),
            },
            Self::Many(many) => match many.len() - at {
                0 => Self::Empty,
                1 => Self::One(many.pop().unwrap()),
                _ => Self::Many(many.split_off(at)),
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct EmphMarker {
    // Delimiter character.
    pub(crate) marker: char,

    // Length of the delimiter run.
    pub(crate) length: usize,

    // Delimiters not yet matched.
    pub(crate) remaining: usize,

    // Whether this run can open or close a pair.
    pub(crate) open: bool,
    pub(crate) close: bool,
}

impl EmphMarker {
    /// Whether all delimiters in this run are matched.
    fn is_empty(&self) -> bool {
        self.remaining == 0
    }

    /// Append unmatched delimiters as literal text.
    fn append_to(&self, content: &mut String) {
        content.reserve(self.remaining * self.marker.len_utf8());
        for _ in 0..self.remaining {
            content.push(self.marker);
        }
    }

    /// Convert unmatched delimiters into a text payload.
    fn into_text(self) -> Text {
        let mut encoded = [0; 4];
        Text::new(self.marker.encode_utf8(&mut encoded).repeat(self.remaining))
    }
}

/// Cached lower search bounds, indexed by marker and
/// `(closer.open as usize) * 3 + length_class`.
///
/// Values are indices into `InlineState.delimiters` and must be clamped when
/// earlier delimiters are removed.
#[derive(Debug, Default)]
struct OpenersBottom(HashMap<char, [usize; 6]>);

impl OpenersBottom {
    fn get(&self, marker: char, parameter: usize) -> usize {
        self.0.get(&marker).map_or(0, |bounds| bounds[parameter])
    }

    fn set(&mut self, marker: char, parameter: usize, value: usize) {
        self.0.entry(marker).or_default()[parameter] = value;
    }

    /// Clamp bounds after delimiters at or past `removal_index` were removed.
    fn rebase_after_removal(&mut self, removal_index: usize) {
        for bound in self.0.values_mut().flatten() {
            *bound = (*bound).min(removal_index);
        }
    }
}

/// Match `closer` against the off-AST delimiter stack, nesting any matched
/// content under the new pair node. Returns `Some(closer)` if unmatched
/// delimiters remain.
fn scan_and_match<const MARKER: char>(
    state: &mut InlineState,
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

#[cfg(feature = "sourcemap")]
fn extend_text_srcmap(
    document: &mut Document,
    target: NodeId,
    added: Option<crate::common::sourcemap::SourcePos>,
) {
    if let (Some(first), Some(last)) = (document.node(target).srcmap(), added) {
        let (start, _) = first.get_byte_offsets();
        let (_, end) = last.get_byte_offsets();
        if start <= end {
            document
                .node_mut(target)
                .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(start, end)));
        }
    }
}

/// Materialize sorted unmatched `delims` (all having `node_pos >= start_pos`)
/// into `nodes[start_pos..]`, merging adjacent `Text` fragments in place.
fn materialize_delimiters(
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
                let content = document.materialize_text(prev).unwrap();
                d.append_to(content);
                #[cfg(feature = "sourcemap")]
                extend_text_srcmap(document, prev, d.srcmap);
                return;
            }
        }
        let text = document.create_node(d.into_text());
        #[cfg(feature = "sourcemap")]
        document.node_mut(text).set_srcmap(d.srcmap);
        nodes.push(text);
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
                let content = document.materialize_text(prev).unwrap();
                d.append_to(content);
                #[cfg(feature = "sourcemap")]
                extend_text_srcmap(document, prev, d.srcmap);
            } else {
                let text = document.create_node(d.into_text());
                #[cfg(feature = "sourcemap")]
                document.node_mut(text).set_srcmap(d.srcmap);
                nodes.push(text);
                prev_text = Some(text);
            }
        }

        if i < tail_slice.len() {
            let id = tail_slice[i];
            if document.node(id).is::<Text>() {
                if let Some(prev) = prev_text {
                    #[cfg(feature = "sourcemap")]
                    let added_map = document.node(id).srcmap();
                    let content = std::mem::take(document.materialize_text(id).unwrap());
                    document.materialize_text(prev).unwrap().push_str(&content);
                    #[cfg(feature = "sourcemap")]
                    extend_text_srcmap(document, prev, added_map);
                    document.discard_node(id);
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

// --- post process ---

#[derive(Debug, Default)]
pub(crate) struct EmphasisCleanup;

impl CoreRule for EmphasisCleanup {
    const NAMES: &'static [&'static str] = &["emphasis_cleanup"];

    fn run(&self, state: &mut CoreState<'_>) {
        let document = &mut *state.document;
        document.finish_cleanup_tracking(|document, node| {
            if needs_cleanup(document, node) {
                document.rewrite_children(node, |document, children| {
                    fragments_join_children(document, children);
                });
            }
        });

        #[cfg(debug_assertions)]
        {
            for event in document.events(document.root()) {
                if let crate::document::StructuralEvent::Enter(node) = event {
                    debug_assert!(
                        !needs_cleanup(document, node.id()),
                        "dirty-parent tracking missed node {:?} ({})",
                        node.id(),
                        node.name()
                    );
                }
            }
        }
    }
}

/// Most containers already have their final children. Avoid detaching and
/// reattaching them unless the fragment pass would actually change something.
fn needs_cleanup(document: &Document, parent: NodeId) -> bool {
    let mut previous_is_text = false;
    for &child in document.children(parent) {
        let node = document.node(child);
        if node.is::<EmphMarker>() {
            return true;
        }

        let text = node.cast::<Text>();
        if text.is_some_and(|text| text.as_str().is_empty() || previous_is_text) {
            return true;
        }

        previous_is_text = text.is_some();
    }
    false
}

/// Merge adjacent text nodes and fix source maps after emphasis matching.
///
/// Unmatched delimiters become text, while matched delimiters may leave source
/// maps split across nested nodes.
///
fn fragments_join_children(document: &mut Document, nodes: &mut Vec<NodeId>) {
    let mut write = 0; // result
    for read in 0..nodes.len() {
        let id = nodes[read];
        let marker = document.node(id).cast::<EmphMarker>().copied();

        // Empty text or a fully matched delimiter run.
        if document
            .node(id)
            .cast::<Text>()
            .is_some_and(|text| text.as_str().is_empty())
            || marker.is_some_and(|marker| marker.is_empty())
        {
            document.discard_node(id);
            continue;
        }

        // Can this merge into the previous text node?
        if write > 0
            && document.node(nodes[write - 1]).is::<Text>()
            && (marker.is_some() || document.node(id).is::<Text>())
        {
            let previous = nodes[write - 1];

            if let Some(marker) = marker {
                // Append directly to avoid a temporary String.
                let content = document.materialize_text(previous).unwrap();
                marker.append_to(content);
            } else {
                let content = std::mem::take(document.materialize_text(id).unwrap());
                document
                    .materialize_text(previous)
                    .unwrap()
                    .push_str(&content);
            }

            #[cfg(feature = "sourcemap")]
            if let (Some(first), Some(last)) =
                (document.node(previous).srcmap(), document.node(id).srcmap())
            {
                let (start, _) = first.get_byte_offsets();
                let (_, end) = last.get_byte_offsets();
                // Extend the source map when ordered; consumers tolerate out-of-range hints.
                if start <= end {
                    document
                        .node_mut(previous)
                        .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(start, end)));
                }
            }

            document.discard_node(id);
        } else {
            if let Some(marker) = marker {
                document.replace_node_value(id, marker.into_text());
            }
            nodes[write] = id;
            write += 1;
        }
    }

    nodes.truncate(write);
}

#[cfg(feature = "sourcemap")]
fn update_pair_sourcemaps(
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
    if ranges
        .iter()
        .any(|&(start, end)| document.source().get(start..end).is_none())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Preset;

    #[test]
    fn cleanup_preflight_preserves_all_fragment_mutations() {
        let mut document = Document::new("", crate::document::Root::new(""));
        let root = document.root();
        let text = document.create_node(Text::new("a"));
        let other_text = document.create_node(Text::new("b"));
        let empty = document.create_node(Text::new(""));
        let other = document.create_node(());
        let marker = document.create_node(EmphMarker {
            marker: '*',
            length: 1,
            remaining: 1,
            open: false,
            close: false,
        });
        let consumed = document.create_node(EmphMarker {
            marker: '*',
            length: 1,
            remaining: 0,
            open: false,
            close: false,
        });
        for (children, expected) in [
            (vec![], false),
            (vec![text], false),
            (vec![other], false),
            (vec![text, other, other_text], false),
            (vec![text, other_text], true),
            (vec![empty], true),
            (vec![other, empty], true),
            (vec![marker], true),
            (vec![consumed], true),
        ] {
            document.take_children(root);
            document.attach_children(root, children);
            assert_eq!(needs_cleanup(&document, root), expected);
        }
    }

    #[test]
    fn literal_closers_stay_text_before_later_emphasis() {
        let md = MarkdownIt::with_preset(Preset::CommonMark);
        let source = "a_ ".repeat(10_000) + "**雪**";
        let document = md.parse(&source);
        let paragraph = document.children(document.root())[0];
        let children = document.children(paragraph);
        assert_eq!(children.len(), 2);
        assert_eq!(
            document.node(children[0]).cast::<Text>().unwrap().as_str(),
            "a_ ".repeat(10_000)
        );
        #[cfg(feature = "sourcemap")]
        assert_eq!(
            document
                .node(children[0])
                .srcmap()
                .unwrap()
                .get_byte_offsets(),
            (0, 30_000)
        );
        #[cfg(feature = "sourcemap")]
        assert_eq!(
            document
                .node(children[1])
                .srcmap()
                .unwrap()
                .get_byte_offsets(),
            (30_000, source.len())
        );
        assert_eq!(
            md.render_document(&document, "html"),
            "<p>".to_owned() + &"a_ ".repeat(10_000) + "<strong>雪</strong></p>\n"
        );
    }

    #[test]
    fn literal_marker_runs_preserve_inline_boundaries() {
        for (source, expected) in [
            ("a_ *b*", "<p>a_ <em>b</em></p>\n"),
            ("_a_b_", "<p><em>a_b</em></p>\n"),
            ("a_b", "<p>a_b</p>\n"),
            ("a_ &amp; b_", "<p>a_ &amp; b_</p>\n"),
            ("a_ \\_ b_", "<p>a_ _ b_</p>\n"),
            ("a_  \nb_", "<p>a_<br />\nb_</p>\n"),
            ("a_ `b_` c_", "<p>a_ <code>b_</code> c_</p>\n"),
            (
                "[a_ **雪**](url)",
                "<p><a href=\"url\">a_ <strong>雪</strong></a></p>\n",
            ),
            ("*a_ b*", "<p><em>a_ b</em></p>\n"),
            (
                "*__[b_a_)___>_",
                "<p>*<strong>[b_a_)</strong><em>&gt;</em></p>\n",
            ),
            (
                "_`__a*_[a_雪*雪*",
                "<p><em>`__a*</em>[a_雪<em>雪</em></p>\n",
            ),
        ] {
            run(source, expected);
        }
    }

    #[test]
    fn cached_openers_bottom_is_rebased_after_matches_remove_nodes() {
        // A `*` match removes nodes; the cached `_` bound must still allow the
        // trailing `_b_` to match.
        for (source, expected) in [
            (" *a_(c_*_b_)9", "<p><em>a_(c_</em><em>b</em>)9</p>\n"),
            (
                " *)😀é\n90é(c_*_b_)9",
                "<p><em>)😀é\n90é(c_</em><em>b</em>)9</p>\n",
            ),
            (
                " *)😀é\r90é(c_*_b_)9!!(< foo -->\n\n    <!-- fo",
                "<p><em>)😀é\n90é(c_</em><em>b</em>)9!!(&lt; foo --&gt;</p>\n<pre><code>&lt;!-- fo\n</code></pre>\n",
            ),
            (
                "> *a_(c_*_b_)9",
                "<blockquote>\n<p><em>a_(c_</em><em>b</em>)9</p>\n</blockquote>\n",
            ),
        ] {
            run(source, expected);
        }
    }

    #[test]
    fn failed_closer_at_cached_bound_can_open_later_emphasis() {
        // A failed closer may still open a later pair; the bound is inclusive.
        run("a*b*c", "<p>a<em>b</em>c</p>\n");
    }

    #[test]
    #[cfg(feature = "sourcemap")]
    fn joining_markers_preserves_first_node_metadata_and_source_maps() {
        let mut document = Document::new("", crate::document::Root::new(""));
        let first = document.create_node(EmphMarker {
            marker: '🦀',
            length: 2,
            remaining: 2,
            open: false,
            close: false,
        });
        document
            .node_mut(first)
            .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(0, 8)));
        document
            .node_mut(first)
            .attrs_mut()
            .push(("class".into(), "kept".into()));
        document.node_mut(first).ext_mut().insert(42_u8);
        let empty = document.create_node(Text::new(""));
        let text = document.create_node(Text::new("雪"));
        document
            .node_mut(text)
            .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(8, 11)));
        let last = document.create_node(EmphMarker {
            marker: '_',
            length: 3,
            remaining: 1,
            open: false,
            close: true,
        });
        document
            .node_mut(last)
            .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(11, 12)));
        let barrier = document.create_node(CustomEmphasis);
        let trailing = document.create_node(EmphMarker {
            marker: '🦀',
            length: 1,
            remaining: 1,
            open: false,
            close: false,
        });
        let mut nodes = vec![first, empty, text, last, barrier, trailing];

        fragments_join_children(&mut document, &mut nodes);

        assert_eq!(nodes, vec![first, barrier, trailing]);
        assert_eq!(
            document.node(first).cast::<Text>().unwrap().as_str(),
            "🦀🦀雪_"
        );
        assert_eq!(
            document.node(first).srcmap().unwrap().get_byte_offsets(),
            (0, 12)
        );
        assert_eq!(document.node(first).attrs()[0].1, "kept");
        assert_eq!(document.node(first).ext().get::<u8>(), Some(&42));
        assert_eq!(
            document.node(trailing).cast::<Text>().unwrap().as_str(),
            "🦀"
        );
        assert!(document.node(trailing).srcmap().is_none());
        for removed in [empty, text, last] {
            assert!(document.get_node(removed).is_none());
        }
    }

    #[test]
    #[cfg(feature = "sourcemap")]
    fn joining_markers_keeps_missing_source_map_and_discards_empty_markers() {
        let mut document = Document::new("", crate::document::Root::new(""));
        let first = document.create_node(Text::new("a"));
        let marker = document.create_node(EmphMarker {
            marker: '_',
            length: 1,
            remaining: 1,
            open: false,
            close: true,
        });
        document
            .node_mut(marker)
            .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(1, 2)));
        let empty = document.create_node(EmphMarker {
            marker: '*',
            length: 1,
            remaining: 0,
            open: false,
            close: false,
        });
        let mut nodes = vec![first, marker, empty];
        fragments_join_children(&mut document, &mut nodes);
        assert_eq!(nodes, vec![first]);
        assert_eq!(document.node(first).cast::<Text>().unwrap().as_str(), "a_");
        assert!(document.node(first).srcmap().is_none());
        assert!(document.get_node(empty).is_none());
    }

    fn run(input: &str, output: &str) {
        let md = &mut MarkdownIt::with_preset(Preset::CommonMark);
        let node = md.parse(input);

        #[cfg(feature = "sourcemap")]
        for event in node.events(node.root()) {
            assert!(event.node().srcmap().is_some());
        }
        assert_eq!(md.render_document(&node, "html"), output);
    }

    /// Parse with only CommonMark paragraph and emphasis rules.
    fn run_minimal(input: &str, output: &str) {
        let md = &mut MarkdownIt::empty();
        crate::plugins::cmark::block::paragraph::add(md);
        crate::plugins::cmark::inline::emphasis::add(md);

        let node = md.parse(input);
        #[cfg(feature = "sourcemap")]
        for event in node.events(node.root()) {
            assert!(event.node().srcmap().is_some());
        }
        assert_eq!(
            md.render_document(&node, "html"),
            output,
            "parser for {input:?}"
        );
    }

    #[test]
    fn cmark_delimiter_cases_with_minimal_registration() {
        let cases: [(&str, &str); 11] = [
            ("*foo*", "<p><em>foo</em></p>\n"),
            ("**foo**", "<p><strong>foo</strong></p>\n"),
            ("***foo***", "<p><em><strong>foo</strong></em></p>\n"),
            ("_foo_bar_baz_", "<p><em>foo_bar_baz</em></p>\n"),
            ("foo *_*", "<p>foo <em>_</em></p>\n"),
            ("*foo**bar*", "<p><em>foo**bar</em></p>\n"),
            ("*foo _bar* baz_", "<p><em>foo _bar</em> baz_</p>\n"),
            (
                "***foo** bar*",
                "<p><em><strong>foo</strong> bar</em></p>\n",
            ),
            (
                "****foo****",
                "<p><strong><strong>foo</strong></strong></p>\n",
            ),
            ("unmatched * marker", "<p>unmatched * marker</p>\n"),
            ("雪 **强调** 雨", "<p>雪 <strong>强调</strong> 雨</p>\n"),
        ];

        for (input, expected) in cases {
            run_minimal(input, expected);
        }
    }

    #[test]
    fn intraword_underscores_inside_emph() {
        run("_foo_bar_baz_", "<p><em>foo_bar_baz</em></p>\n");
    }

    #[test]
    fn lone_underscore_inside_emph() {
        run("foo *_*", "<p>foo <em>_</em></p>\n");
    }

    #[test]
    fn crossed_delimiters_leave_marker_inside_emph() {
        run("*foo _bar* baz_", "<p><em>foo _bar</em> baz_</p>\n");
    }

    #[derive(Debug)]
    struct CustomEmphasis;

    struct CustomRenderer;
    impl crate::render::NodeRenderer<CustomEmphasis> for CustomRenderer {
        fn render(
            &self,
            node: &crate::document::Node,
            _: &CustomEmphasis,
            ctx: &mut crate::render::RenderContext<'_>,
            out: &mut crate::render::Writer,
        ) {
            out.write_str("<x>");
            ctx.render_children(node.id(), out);
            out.write_str("</x>");
        }
    }
    #[test]
    #[cfg(feature = "sourcemap")]
    fn unicode_marker_uses_byte_offsets_for_source_maps() {
        let mut md = MarkdownIt::empty();
        crate::plugins::cmark::block::paragraph::add(&mut md);

        md.add_renderer::<CustomEmphasis, _>("html", CustomRenderer);
        add_with::<'🦀', 1, true>(&mut md, |document| document.create_node(CustomEmphasis));

        let root = md.parse("a 🦀雪🦀 b");

        assert_eq!(md.render_document(&root, "html"), "<p>a <x>雪</x> b</p>\n",);

        let paragraph = root.children(root.root())[0];
        let wrapper = root.node(root.children(paragraph)[1]);
        assert_eq!(wrapper.srcmap().unwrap().get_byte_offsets(), (2, 13),);
    }

    #[test]
    fn repeated_unicode_marker_counts_chars_and_consumes_bytes() {
        let mut md = MarkdownIt::empty();
        crate::plugins::cmark::block::paragraph::add(&mut md);

        md.add_renderer::<CustomEmphasis, _>("html", CustomRenderer);
        add_with::<'🦀', 2, true>(&mut md, |document| document.create_node(CustomEmphasis));

        let root = md.parse("🦀🦀雪🦀🦀");

        assert_eq!(md.render_document(&root, "html"), "<p><x>雪</x></p>\n",);

        #[cfg(feature = "sourcemap")]
        {
            let paragraph = root.children(root.root())[0];
            let wrapper = root.node(root.children(paragraph)[0]);
            #[cfg(feature = "sourcemap")]
            assert_eq!(wrapper.srcmap().unwrap().get_byte_offsets(), (0, 19),);

            #[cfg(feature = "sourcemap")]
            let text = root.node(wrapper.children()[0]);
            #[cfg(feature = "sourcemap")]
            assert_eq!(text.srcmap().unwrap().get_byte_offsets(), (8, 11),);
        }
    }

    #[cfg(feature = "sourcemap")]
    #[test]
    fn pair_source_maps_skip_invalid_hints() {
        use crate::common::sourcemap::SourcePos;

        let source = "***";
        let mut document = Document::new(source, crate::document::Root::new(source));
        let root = document.root();
        let pair = document.create_node(Text::new("x"));
        document.push_child(root, pair);

        // Too short for the marker bytes: leave all maps untouched instead of
        // underflowing the subtraction.
        let mut opener_map = Some(SourcePos::new(0, 1));
        let mut closer_map = Some(SourcePos::new(2, 3));
        update_pair_sourcemaps(&mut document, &mut opener_map, &mut closer_map, pair, 2);
        assert_eq!(opener_map.unwrap().get_byte_offsets(), (0, 1));
        assert_eq!(closer_map.unwrap().get_byte_offsets(), (2, 3));
        assert!(document.node(pair).srcmap().is_none());

        // Reversed hints are ignored instead of producing reversed ranges.
        opener_map = Some(SourcePos::new(2, 1));
        update_pair_sourcemaps(&mut document, &mut opener_map, &mut closer_map, pair, 0);
        assert_eq!(opener_map.unwrap().get_byte_offsets(), (2, 1));

        // Well-formed hints are still updated as before.
        opener_map = Some(SourcePos::new(0, 2));
        closer_map = Some(SourcePos::new(1, 3));
        update_pair_sourcemaps(&mut document, &mut opener_map, &mut closer_map, pair, 1);
        assert_eq!(opener_map.unwrap().get_byte_offsets(), (0, 1));
        assert_eq!(closer_map.unwrap().get_byte_offsets(), (2, 3));
        assert_eq!(
            document.node(pair).srcmap().unwrap().get_byte_offsets(),
            (1, 2)
        );
    }

    #[test]
    fn dirty_parent_tracking_covers_empty_text_consumed_markers_edits_and_parent_links() {
        use crate::document::edit::EditBatch;

        let md = MarkdownIt::with_preset(Preset::CommonMark);

        // Exercise every mutation source before running EmphasisCleanup directly.
        let mut doc = Document::new("", crate::document::Root::new(""));
        doc.start_cleanup_tracking();
        let root = doc.root();

        // 1. Clean container with metadata-only edits on a detached Text stays clean.
        let clean_parent = doc.create_node(CustomEmphasis);
        let clean_child = doc.create_node(Text::new("untouched"));
        doc.node_mut(clean_child)
            .attrs_mut()
            .push(("data-k".into(), "v".into()));
        #[cfg(feature = "sourcemap")]
        doc.node_mut(clean_child)
            .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(0, 9)));
        doc.push_child(clean_parent, clean_child);
        doc.push_child(root, clean_parent);
        assert!(!doc.has_dirty_cleanup_parents());

        // 2. Empty Text, remaining==0 marker, and unmatched marker + Text merge.
        let p_fragments = doc.create_node(CustomEmphasis);
        let t_prefix = doc.create_node(Text::new("a"));
        let m_zero = doc.create_node(EmphMarker {
            marker: '*',
            length: 2,
            remaining: 0,
            open: true,
            close: true,
        });
        let t_empty = doc.create_node(Text::new(""));
        let m_unmatched = doc.create_node(EmphMarker {
            marker: '_',
            length: 2,
            remaining: 1,
            open: false,
            close: true,
        });
        let t_suffix = doc.create_node(Text::new("b"));
        let m_standalone = doc.create_node(EmphMarker {
            marker: '*',
            length: 1,
            remaining: 1,
            open: true,
            close: false,
        });
        let barrier = doc.create_node(CustomEmphasis);
        doc.attach_children(
            p_fragments,
            vec![
                t_prefix,
                m_zero,
                t_empty,
                m_unmatched,
                t_suffix,
                barrier,
                m_standalone,
            ],
        );
        doc.push_child(root, p_fragments);

        // 3. Attached non-empty Text cleared via set_content / EditBatch.
        let p_edited = doc.create_node(CustomEmphasis);
        let t_cleared = doc.create_node(Text::new("will clear"));
        let t_kept = doc.create_node(Text::new("kept"));
        doc.push_child(p_edited, t_cleared);
        doc.push_child(root, p_edited);
        doc.value_mut::<Text>(t_cleared).unwrap().set_content("");
        doc.insert_after(t_cleared, t_kept);

        let p_batch = doc.create_node(CustomEmphasis);
        let t_batch = doc.create_node(Text::new("x"));
        doc.push_child(p_batch, t_batch);
        doc.push_child(root, p_batch);
        let mut batch = EditBatch::new();
        batch.replace_text(t_batch, 0..1, "");
        batch.commit(&mut doc);

        // 4. Removing a middle separator exposes two adjacent Text siblings.
        let p_removed_mid = doc.create_node(CustomEmphasis);
        let t_left = doc.create_node(Text::new("left-"));
        let mid = doc.create_node(CustomEmphasis);
        let t_right = doc.create_node(Text::new("right"));
        doc.attach_children(p_removed_mid, vec![t_left, mid, t_right]);
        doc.push_child(root, p_removed_mid);
        doc.remove_node(mid);

        // 5. Stale dirty parent deleted before cleanup runs must not panic.
        let p_deleted = doc.create_node(CustomEmphasis);
        let t_deleted = doc.create_node(Text::new(""));
        doc.push_child(p_deleted, t_deleted);
        doc.push_child(root, p_deleted);
        doc.remove_node(p_deleted);

        let mut state = CoreState::new("", &md, &mut doc);
        EmphasisCleanup.run(&mut state);

        assert!(!doc.has_dirty_cleanup_parents());
        assert_eq!(doc.children(clean_parent), &[clean_child]);
        assert_eq!(doc.parent(clean_child), Some(clean_parent));

        assert_eq!(
            doc.children(p_fragments),
            &[t_prefix, barrier, m_standalone]
        );
        assert_eq!(doc.text(t_prefix), Some("a_b"));
        assert_eq!(doc.text(m_standalone), Some("*"));
        for &alive in &[t_prefix, barrier, m_standalone] {
            assert_eq!(doc.parent(alive), Some(p_fragments));
        }
        for dead in [m_zero, t_empty, t_suffix] {
            assert!(doc.get_node(dead).is_none());
        }

        assert_eq!(doc.children(p_edited), &[t_kept]);
        assert_eq!(doc.parent(t_kept), Some(p_edited));
        assert!(doc.get_node(t_cleared).is_none());

        assert!(doc.children(p_batch).is_empty());
        assert!(doc.get_node(t_batch).is_none());

        assert_eq!(doc.children(p_removed_mid), &[t_left]);
        assert_eq!(doc.text(t_left), Some("left-right"));
        assert_eq!(doc.parent(t_left), Some(p_removed_mid));
        assert!(doc.get_node(t_right).is_none());
    }

    #[test]
    fn plugin_created_markers_are_cleaned_without_touching_detached_subtrees() {
        struct InsertMarkers;

        impl CoreRule for InsertMarkers {
            fn run(&self, state: &mut CoreState<'_>) {
                let doc = &mut *state.document;
                let marker = EmphMarker {
                    marker: '*',
                    length: 1,
                    remaining: 1,
                    open: true,
                    close: false,
                };
                let attached = doc.create_node(CustomEmphasis);
                let attached_marker = doc.create_node(marker);
                doc.push_child(attached, attached_marker);
                doc.push_child(doc.root(), attached);

                let replaced = doc.create_node(CustomEmphasis);
                let replaced_marker = doc.create_node(());
                let mut batch = crate::document::edit::EditBatch::new();
                batch.replace_value(replaced_marker, marker);
                batch.commit(doc);
                doc.push_child(replaced, replaced_marker);
                doc.push_child(doc.root(), replaced);

                let detached = doc.create_node(CustomEmphasis);
                let nested = doc.create_node(CustomEmphasis);
                let empty = doc.create_node(Text::new(""));
                doc.push_child(detached, nested);
                doc.push_child(nested, empty);
                state.root_ext_mut().insert(empty);
            }
        }

        let mut md = MarkdownIt::with_preset(Preset::CommonMark);
        md.add_rule_instance(InsertMarkers)
            .before::<EmphasisCleanup>();
        let doc = md.parse("");
        let children = doc.children(doc.root());
        assert_eq!(children.len(), 2);
        for &child in children {
            assert_eq!(doc.text(doc.children(child)[0]), Some("*"));
        }
        let root = doc.value::<crate::document::Root>(doc.root()).unwrap();
        let empty = *root.ext.get::<NodeId>().unwrap();
        assert_eq!(doc.text(empty), Some(""));
    }

    #[test]
    fn cleanup_tracking_stops_when_the_rule_runs() {
        struct AddEmptyText;

        impl CoreRule for AddEmptyText {
            fn run(&self, state: &mut CoreState<'_>) {
                let doc = &mut *state.document;
                let child = doc.create_node(Text::new(""));
                doc.push_child(doc.root(), child);
            }
        }

        let mut md = MarkdownIt::with_preset(Preset::CommonMark);
        md.add_rule_instance(AddEmptyText)
            .after::<EmphasisCleanup>();
        let mut doc = md.parse("");
        let child = doc.children(doc.root())[0];
        assert_eq!(doc.text(child), Some(""));
        assert!(!doc.has_dirty_cleanup_parents());

        for _ in 0..32 {
            let parent = doc.create_node(CustomEmphasis);
            let child = doc.create_node(Text::new(""));
            doc.push_child(parent, child);
            doc.discard_node(parent);
        }
        assert!(!doc.has_dirty_cleanup_parents());

        let mut md = MarkdownIt::empty();
        md.add_rule_instance(AddEmptyText);
        let doc = md.parse("");
        assert!(!doc.has_dirty_cleanup_parents());
    }

    #[test]
    fn cleanup_handles_a_document_replaced_by_a_core_rule() {
        struct ReplaceDocument;

        impl CoreRule for ReplaceDocument {
            fn run(&self, state: &mut CoreState<'_>) {
                let mut doc = Document::new("", crate::document::Root::new(""));
                let empty = doc.create_node(Text::new(""));
                doc.push_child(doc.root(), empty);
                *state.document = doc;
            }
        }

        let mut md = MarkdownIt::with_preset(Preset::CommonMark);
        md.add_rule_instance(ReplaceDocument)
            .after::<InlineParserRule>()
            .before::<EmphasisCleanup>();
        let doc = md.parse("");
        assert!(doc.children(doc.root()).is_empty());
    }
}
