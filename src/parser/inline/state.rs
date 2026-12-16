//! Inline parsing state, source mapping, and nested parse sessions.

use std::borrow::Cow;
use std::cell::{OnceCell, Ref, RefMut};
use std::ops::Range;

use super::{InlineRuleFns, InlineRunRunner, RuleSet, ScanHook};
use crate::MarkdownIt;
use crate::common::extset::{InlineRootExtSet, RootExtSet};
use crate::common::stack;
use crate::document::{Document, NodeChildren, NodeId, Text};

mod probe;
mod scan_cache;

pub(in crate::parser::inline) use scan_cache::ScanLimitCache;
use scan_cache::{SharedScanCache, SharedScanSlot};

/// Hooks selected once per full source and shared by child sessions.
type ScanHookCache<'a> = Cow<'a, OnceCell<Vec<ScanHook>>>;

/// Mutable state for one inline parsing session.
///
/// An `InlineState` tracks the current source window, cursor, nesting and link
/// context, accumulated nodes, and source mapping. Rules inspect the cursor via
/// [`remaining`](Self::remaining), add nodes to the document, and return the
/// number of consumed bytes.
///
/// [`parse_subrange`](Self::parse_subrange) runs a nested session over a child
/// range. Child sessions share the document and parser caches but have their
/// own cursor, node buffer, and pending text.
pub struct InlineState<'a> {
    /// Markdown source.
    pub(crate) src: Cow<'a, str>,

    /// Minimum allowed byte offset for the active inline session window.
    pub(crate) pos_min: usize,

    /// Current byte offset in `src`, it must respect char boundaries.
    pub(crate) pos: usize,

    /// Maximum allowed byte offset in `src`, it must respect char boundaries.
    pub(crate) pos_max: usize,

    /// Link to parser instance.
    md: &'a MarkdownIt,

    /// For each line, it holds offset of the start of the line in original
    /// markdown source and offset of the start of the line in `src`.
    #[cfg(feature = "sourcemap")]
    mapping: Cow<'a, [(usize, usize)]>,

    /// Counter used to prevent recursion by image and link rules.
    pub(crate) depth: u32,

    pub(crate) inline_ext: InlineRootExtSet,

    /// Nesting-limit decisions and shared caches, allocated lazily on first use.
    scan_limit_cache: SharedScanCache<'a>,

    pub(crate) root_ext: Option<&'a RootExtSet>,

    /// Link-nesting counters inherited across child sessions.
    pub(crate) links: LinkContext,

    /// Re-entrancy guards active during boundary probes.
    pub(crate) suppression: ProbeSuppression,

    pub(crate) ruleset: &'a RuleSet,

    /// Hooks selected once per full source; child sessions share the same cell.
    scan_hooks: ScanHookCache<'a>,

    /// Nodes accumulated for the current inline container; rules append to it.
    nodes: NodeChildren,

    /// Off-AST emphasis delimiter stack for this inline session.
    pub(in crate::parser::inline) delimiters: super::helpers::emph_pair::PendingDelimiters,

    /// Arena shared by nested inline sessions.
    pub document: &'a mut Document,

    pending_text: Option<(usize, usize)>,
}

impl<'a> InlineState<'a> {
    // --- Accessors ---

    /// The unconsumed inline source visible to the current rule.
    #[inline]
    pub fn remaining(&self) -> &str {
        &self.src[self.pos..self.pos_max]
    }

    /// The already-consumed inline source within the active session window,
    /// immediately preceding [`remaining`](Self::remaining).
    #[inline]
    pub fn before(&self) -> &str {
        &self.src[self.pos_min..self.pos]
    }

    /// The character immediately preceding the current cursor within the active
    /// session window, or `None` at the start of the window.
    #[inline]
    pub fn prev_char(&self) -> Option<char> {
        self.before().chars().next_back()
    }

    /// Borrow the current source window and document independently.
    #[inline]
    pub fn remaining_and_document(&mut self) -> (&str, &mut Document) {
        (&self.src[self.pos..self.pos_max], &mut *self.document)
    }

    /// Parser instance that owns this inline rule.
    #[inline]
    pub fn markdown_it(&self) -> &'a MarkdownIt {
        self.md
    }

    /// Whether the current inline session is nested inside a Markdown link
    /// label or an open raw HTML anchor tag (used to prevent nested anchors).
    #[inline]
    pub fn in_link(&self) -> bool {
        self.links.in_link()
    }

    /// Document-wide extensions collected during block parsing (for example
    /// [`ReferenceMap`](crate::reference::ReferenceMap)), if available.
    #[inline]
    pub fn root_ext(&self) -> Option<&'a RootExtSet> {
        self.root_ext
    }

    /// Extension caches shared by nested sessions over the same source.
    ///
    /// Scope: shared across the root inline session and normal child sessions
    /// over the same source window, and cleared when the root inline session
    /// ends. Paired-span boundary probes run against an isolated probe cache
    /// with its own `shared_ext`, so entries must affect performance only.
    /// Drop the returned [`RefMut`] before calling
    /// [`parse_subrange`](Self::parse_subrange) or invoking rules that may
    /// borrow `shared_ext` again, or borrowing will panic.
    #[inline]
    pub fn shared_ext(&self) -> RefMut<'_, InlineRootExtSet> {
        RefMut::map(self.scan_limit_cache().borrow_mut(), |cache| &mut cache.ext)
    }

    /// Borrow `shared_ext` only if its storage is already initialized.
    ///
    /// Unlike [`shared_ext`](Self::shared_ext), this does not allocate the lazy
    /// scan cache, so callers can check for an existing entry before deciding
    /// whether creating the cache is worthwhile.
    #[allow(dead_code)] // currently only used by the linkify feature
    #[inline]
    pub(crate) fn shared_ext_if_init(&self) -> Option<Ref<'_, InlineRootExtSet>> {
        self.scan_limit_cache_if_init()
            .map(|cache| Ref::map(cache.borrow(), |cache| &cache.ext))
    }

    /// Register a callback to run after this session's pending text is flushed.
    ///
    /// Callbacks run once, in registration order, before nodes attach to their
    /// parent. Child sessions finish first; boundary scans never run callbacks.
    /// Register during parsing.
    pub fn on_finish(&mut self, callback: fn(&mut InlineState<'_>)) {
        self.inline_ext
            .get_or_insert_default::<FinishCallbacks>()
            .0
            .push(callback);
    }

    /// Nodes accumulated by this inline session.
    #[inline]
    pub fn nodes(&self) -> &[NodeId] {
        &self.nodes
    }

    // --- Root parsing ---

    pub(in crate::parser) fn parse(
        document: &'a mut Document,
        src: String,
        mapping: crate::parser::inline::InlineMapping,
        md: &'a MarkdownIt,
        ruleset: &'a RuleSet,
        root_ext: Option<&'a RootExtSet>,
    ) -> NodeChildren {
        #[cfg(not(feature = "sourcemap"))]
        let _ = mapping;
        #[cfg(feature = "sourcemap")]
        let mapping = if mapping.first().is_some_and(|&(offset, _)| offset != 0)
            || !mapping.is_sorted_by_key(|&(offset, _)| offset)
        {
            Vec::new()
        } else {
            mapping
        };
        let mut start = 0;
        let mut end = src.len();
        let mut bytes = src.as_bytes().iter();
        while let Some(b' ' | b'\t') = bytes.next_back() {
            end -= 1;
        }
        while let Some(b' ' | b'\t') = bytes.next() {
            start += 1;
        }
        if start == end {
            return NodeChildren::Empty;
        }

        // Only the leading text rule may consume a prefix before plugins run.
        // Carry partial matches into tokenize so mixed paragraphs scan it once.
        let mut pos = start;
        if ruleset.leading_text_scanner() {
            pos += ruleset.text_scanner().find(&src[start..end]);
            if pos == end {
                let text = document.create_node(owned_text(src, start, end));
                #[cfg(feature = "sourcemap")]
                document
                    .node_mut(text)
                    .set_srcmap(Self::map_range(&mapping, start, end));
                return NodeChildren::One([text]);
            }
        }

        let mut state = Self {
            pos_min: start,
            pos,
            pos_max: end,
            src: Cow::Owned(src),
            md,
            #[cfg(feature = "sourcemap")]
            mapping: Cow::Owned(mapping),
            depth: 0,
            inline_ext: InlineRootExtSet::new(),
            scan_limit_cache: Cow::Owned(SharedScanSlot::default()),
            root_ext,
            links: LinkContext::default(),
            suppression: ProbeSuppression::default(),
            ruleset,
            scan_hooks: Cow::Owned(OnceCell::new()),
            nodes: NodeChildren::new(),
            delimiters: super::helpers::emph_pair::PendingDelimiters::new(),
            document,
            pending_text: (pos > start).then_some((start, pos)),
        };
        state.tokenize_from(true);
        state.finish()
    }

    // --- Nested parsing ---

    /// Parse a byte range relative to `remaining()` as independent children.
    ///
    /// Preserves whitespace and original source coordinates. Returns `None` for
    /// reversed, out-of-bounds, or non-UTF-8-boundary ranges. An empty valid range
    /// returns an empty vector. Parent cursor and scratch are unchanged; children
    /// are allocated in the shared arena. Children finish local cleanup before
    /// returning; document-level core transformations run later. At the nesting
    /// limit, the child range is emitted as literal text without running rules.
    pub fn parse_subrange(&mut self, range: Range<usize>) -> Option<Vec<NodeId>> {
        self.parse_child_at(range, self.depth.saturating_add(1), self.links, |_| {})
            .map(NodeChildren::into_vec)
    }

    /// Like [`parse_subrange`](Self::parse_subrange), but marks the nested
    /// session as inside a link with the same context as built-in Markdown link
    /// labels: [`in_link`](Self::in_link) returns `true`, nested bracket links,
    /// custom rules that check `in_link()`, and `linkify` are suppressed, while
    /// images and `<autolink>` follow CommonMark/markdown-it.js semantics.
    pub fn parse_subrange_in_link(&mut self, range: Range<usize>) -> Option<Vec<NodeId>> {
        self.parse_child_at(
            range,
            self.depth.saturating_add(1),
            self.links.enter_markdown_link(),
            |_| {},
        )
        .map(NodeChildren::into_vec)
    }

    /// Parse `range` as a child session with explicit nesting and link context.
    ///
    /// Runs directly so extensions installed by `configure` survive.
    pub(crate) fn parse_child_at(
        &mut self,
        range: Range<usize>,
        depth: u32,
        links: LinkContext,
        configure: impl FnOnce(&mut InlineState<'_>),
    ) -> Option<NodeChildren> {
        let mut child = self.child_state_at(range, depth, links)?;
        configure(&mut child);
        Some(child.run_child_session())
    }

    /// Create a child state over `range` that consumes one nesting level.
    ///
    /// The child starts with fresh scratch, nodes and pending text.
    #[cfg(test)]
    pub(crate) fn child_state(&mut self, range: Range<usize>) -> Option<InlineState<'_>> {
        self.child_state_at(range, self.depth.saturating_add(1), self.links)
    }

    /// Create a child state with explicit nesting and link context.
    pub(crate) fn child_state_at(
        &mut self,
        range: Range<usize>,
        depth: u32,
        links: LinkContext,
    ) -> Option<InlineState<'_>> {
        self.child_session_at(range, depth, links)
            .map(|session| session.state)
    }

    /// Like [`child_state_at`](Self::child_state_at), but returns the source
    /// window too.
    pub(crate) fn child_session_at(
        &mut self,
        range: Range<usize>,
        depth: u32,
        links: LinkContext,
    ) -> Option<ChildSession<'_>> {
        self.remaining().get(range.clone())?;
        let start = self.pos + range.start;
        let end = self.pos + range.end;
        let source = self.src.as_ref();

        #[cfg(debug_assertions)]
        super::validation::inline_range(source, start, end);

        let child = InlineState {
            src: Cow::Borrowed(source),
            pos_min: start,
            pos: start,
            pos_max: end,
            md: self.md,
            #[cfg(feature = "sourcemap")]
            mapping: Cow::Borrowed(self.mapping.as_ref()),
            depth,
            inline_ext: InlineRootExtSet::new(),
            scan_limit_cache: Cow::Borrowed(self.scan_limit_cache.as_ref()),
            root_ext: self.root_ext,
            links,
            suppression: self.suppression,
            ruleset: self.ruleset,
            scan_hooks: Cow::Borrowed(self.scan_hooks.as_ref()),
            nodes: NodeChildren::new(),
            delimiters: super::helpers::emph_pair::PendingDelimiters::new(),
            document: &mut *self.document,
            pending_text: None,
        };
        Some(ChildSession {
            source: &source[start..end],
            state: child,
        })
    }

    /// Run this child session to completion and return its nodes.
    ///
    /// Uses session cleanup and a fresh stack segment.
    fn run_child_session(&mut self) -> NodeChildren {
        stack::maybe_grow!(self.run_child_session_body())
    }

    #[inline(always)]
    fn run_child_session_body(&mut self) -> NodeChildren {
        self.tokenize();
        self.finish()
    }

    // --- Text and node helpers ---

    /// Append a node accumulated by this inline session.
    #[inline]
    pub(crate) fn push_node(&mut self, node: NodeId) {
        self.nodes.push(node);
    }

    /// Detach every node at or past `at`, returning them in order.
    #[inline]
    pub(crate) fn split_off_nodes(&mut self, at: usize) -> NodeChildren {
        self.nodes.split_off(at)
    }

    #[inline]
    pub(in crate::parser::inline) fn take_delimiters_and_nodes_mut(
        &mut self,
    ) -> (
        &mut Document,
        &mut NodeChildren,
        super::helpers::emph_pair::PendingDelimiters,
    ) {
        let delimiters = std::mem::take(&mut self.delimiters);
        (self.document, &mut self.nodes, delimiters)
    }

    #[inline]
    pub(in crate::parser::inline) fn document_and_nodes_mut(
        &mut self,
    ) -> (&mut Document, &mut NodeChildren) {
        (self.document, &mut self.nodes)
    }

    #[inline]
    pub(crate) fn trailing_text(&self) -> &str {
        self.pending_text
            .map_or("", |(start, end)| &self.src[start..end])
    }

    #[inline]
    pub(crate) fn pop_trailing_text(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        let (start, end) = self.pending_text.expect("trailing text must exist");
        debug_assert!(count <= end - start && self.src.is_char_boundary(end - count));
        self.pending_text = (start < end - count).then_some((start, end - count));
    }

    pub(crate) fn push_text(&mut self, start: usize, end: usize) {
        match self.pending_text {
            Some((pending_start, pending_end)) if pending_end == start => {
                self.pending_text = Some((pending_start, end));
            }
            Some(_) => {
                self.flush_text();
                self.pending_text = Some((start, end));
            }
            None => self.pending_text = Some((start, end)),
        }
    }

    #[inline]
    pub(crate) fn flush_text(&mut self) {
        if let Some((start, end)) = self.pending_text.take() {
            self.flush_text_range(start, end);
        }
    }

    #[inline(never)]
    fn flush_text_range(&mut self, start: usize, end: usize) {
        let text = self
            .document
            .create_node(Text::from_str(&self.src[start..end]));
        #[cfg(feature = "sourcemap")]
        {
            let srcmap = self.get_map(start, end);
            self.document.node_mut(text).set_srcmap(srcmap);
        }
        self.nodes.push(text);
    }

    // --- Source mapping ---

    /// Map an inline source range to best-effort document byte offsets.
    ///
    /// Returns `None` if an endpoint cannot be mapped, arithmetic overflows,
    /// or the mapped range is reversed. Callers can use `str::get` to check
    /// document bounds and UTF-8 boundaries before slicing.
    #[cfg(feature = "sourcemap")]
    pub(crate) fn get_map(
        &self,
        start: usize,
        end: usize,
    ) -> Option<crate::common::sourcemap::SourcePos> {
        Self::map_range(&self.mapping, start, end)
    }

    #[cfg(feature = "sourcemap")]
    fn map_range(
        mapping: &[(usize, usize)],
        start: usize,
        end: usize,
    ) -> Option<crate::common::sourcemap::SourcePos> {
        let source_pos = |pos| {
            let line = match mapping.binary_search_by(|entry| entry.0.cmp(&pos)) {
                Ok(index) => index,
                Err(index) => index.checked_sub(1)?,
            };
            let (dst, src) = *mapping.get(line)?;
            src.checked_add(pos.checked_sub(dst)?)
        };
        let start = source_pos(start)?;
        let end = source_pos(end)?;
        (start <= end).then(|| crate::common::sourcemap::SourcePos::new(start, end))
    }

    // --- Scan hooks ---

    pub(super) fn scan_hooks(&self) -> &[ScanHook] {
        self.scan_hooks
            .get_or_init(|| super::select_scan_hooks(self.md, &self.src))
    }

    // --- Rule execution ---

    #[inline(always)]
    fn run_rule(&mut self, index: usize, entry: &InlineRuleFns) -> Option<(Option<NodeId>, usize)> {
        let run = |state: &mut InlineState<'_>| match &entry.run {
            InlineRunRunner::Static(run) => run(state),
            InlineRunRunner::Dynamic(run) => run(state),
        };

        // additional checks
        #[cfg(debug_assertions)]
        let result = super::validation::run_inline(self, index, run);

        // normal, faster
        #[cfg(not(debug_assertions))]
        let result = {
            let _ = index;
            run(self)
        };

        result
    }

    // --- Main parsing loop ---

    fn tokenize(&mut self) {
        self.tokenize_from(false);
    }

    fn tokenize_from(&mut self, prefix_scanned: bool) {
        if self.depth >= self.md.max_nesting {
            if self.pos < self.pos_max {
                self.push_text(self.pos, self.pos_max);
                self.pos = self.pos_max;
            }
            return;
        }

        let ruleset = self.ruleset;
        let rules = &ruleset.rules;
        let text_scanner = ruleset
            .leading_text_scanner()
            .then(|| ruleset.text_scanner());
        let skip_text = usize::from(text_scanner.is_some());
        let mut scan = if prefix_scanned { None } else { text_scanner };
        while self.pos < self.pos_max {
            if let Some(scanner) = scan {
                let len = scanner.find(self.remaining());
                if len != 0 {
                    self.push_text(self.pos, self.pos + len);
                    self.pos += len;
                    if self.pos == self.pos_max {
                        break;
                    }
                }
            }
            scan = text_scanner;
            // The text scan already stopped on the next marker.
            let marker = self.remaining().chars().next().unwrap();
            let mut matched = None;
            for &index in &rules.candidates(marker)[skip_text..] {
                let entry = &rules.entries[index];
                let start = self.pos;

                if let Some(result) = self.run_rule(index, entry) {
                    inline_progress(
                        index,
                        self.src.as_ref(),
                        start,
                        self.pos,
                        self.pos_max,
                        result.1,
                    );
                    matched = Some(result);
                    break;
                }
            }

            if let Some((node, len)) = matched {
                self.pos += len;
                if let Some(node) = node {
                    self.flush_text();
                    #[cfg(feature = "sourcemap")]
                    let srcmap = self.get_map(self.pos - len, self.pos);
                    #[cfg(feature = "sourcemap")]
                    self.document.node_mut(node).set_srcmap(srcmap);
                    self.nodes.push(node);
                }
            } else {
                let len = marker.len_utf8();
                self.push_text(self.pos, self.pos + len);
                self.pos += len;
            }
        }
    }

    fn finish(&mut self) -> NodeChildren {
        // Only reuse an owned input buffer; cloning a borrowed parent source
        // for each child range would be quadratic.
        if self.nodes.is_empty() && self.delimiters.is_empty() && matches!(self.src, Cow::Owned(_))
        {
            if let Some((start, end)) = self.pending_text.take() {
                #[cfg(feature = "sourcemap")]
                let srcmap = self.get_map(start, end);
                let content = std::mem::take(&mut self.src).into_owned();
                let text = self.document.create_node(owned_text(content, start, end));
                #[cfg(feature = "sourcemap")]
                self.document.node_mut(text).set_srcmap(srcmap);
                self.nodes.push(text);
            }
        }
        self.flush_text();

        if !self.delimiters.is_empty() {
            super::helpers::emph_pair::flush_unmatched_delimiters(self);
        }

        if let Some(callbacks) = self.inline_ext.remove::<FinishCallbacks>() {
            for callback in callbacks.0 {
                callback(self);
            }
        }

        std::mem::replace(&mut self.nodes, NodeChildren::new())
    }
}

pub(crate) struct ChildSession<'a> {
    pub(crate) source: &'a str,
    pub(crate) state: InlineState<'a>,
}

#[derive(Debug, Default)]
struct FinishCallbacks(Vec<fn(&mut InlineState<'_>)>);

/// Link-nesting counters tracked across an inline session.
///
/// The three fields have distinct lifecycles:
/// - [`link_level`](Self::link_level): signed counter for `linkify` (active
///   when `<= 0`). Adjusted by both Markdown link labels and raw HTML
///   `<a>`/`</a>`, so unmatched `</a>` can drive it negative.
/// - [`markdown_link_depth`](Self::markdown_link_depth): non-negative depth of
///   enclosing Markdown link labels. Unaffected by raw `</a>`; drives
///   [`InlineState::in_link`] and nested bracket-link rejection.
/// - [`html_link_depth`](Self::html_link_depth): clamped non-negative depth of
///   open raw HTML `<a>` tags (including HTML5 `<a/>`); drives
///   [`InlineState::in_link`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct LinkContext {
    /// Counter used to disable inline linkifier execution inside raw HTML and
    /// Markdown links.
    pub(crate) link_level: i32,
    /// Nesting depth of Markdown link labels (for `in_link()`).
    pub(crate) markdown_link_depth: u32,
    /// Clamped non-negative nesting depth of raw HTML `<a>` tags (for `in_link()`).
    pub(crate) html_link_depth: u32,
}

impl LinkContext {
    #[inline]
    pub(crate) fn in_link(self) -> bool {
        self.markdown_link_depth > 0 || self.html_link_depth > 0
    }

    /// Enter a nested Markdown link label with saturating counters.
    #[inline]
    pub(crate) fn enter_markdown_link(self) -> Self {
        Self {
            link_level: self.link_level.saturating_add(1),
            markdown_link_depth: self.markdown_link_depth.saturating_add(1),
            html_link_depth: self.html_link_depth,
        }
    }

    /// Enter a nested Markdown link label, panicking if `link_level` overflows.
    #[inline]
    pub(crate) fn enter_markdown_link_checked(self) -> Self {
        Self {
            link_level: self
                .link_level
                .checked_add(1)
                .expect("inline link nesting level overflow"),
            markdown_link_depth: self.markdown_link_depth.saturating_add(1),
            html_link_depth: self.html_link_depth,
        }
    }

    /// Apply a raw HTML anchor tag delta to `link_level` and `html_link_depth`.
    #[inline]
    pub(crate) fn apply_html_anchor(&mut self, link_level_delta: i32, html_link_delta: i32) {
        self.link_level = self
            .link_level
            .checked_add(link_level_delta)
            .expect("inline link level overflow");
        if html_link_delta > 0 {
            self.html_link_depth = self.html_link_depth.saturating_add(html_link_delta as u32);
        } else if html_link_delta < 0 {
            self.html_link_depth = self
                .html_link_depth
                .saturating_sub(html_link_delta.unsigned_abs());
        }
    }
}

/// Re-entrancy suppression flags set only during internal boundary probes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ProbeSuppression {
    /// When set, bracket-based link rules decline to match. Full-link label
    /// scanning handles `[` / `![` itself so it never re-enters the whole
    /// inline dispatcher.
    pub(crate) bracket_links: bool,
    /// When set, inline container rules decline to match during pair probing.
    pub(crate) inline_containers: bool,
}

fn owned_text(mut content: String, start: usize, end: usize) -> Text {
    content.truncate(end);
    if start != 0 {
        content.drain(..start);
    }
    Text::from_string_buffer(content)
}

/// Assert that a successful rule advances from `start` and stays within the
/// source window on a UTF-8 boundary. Also enforced in release builds, since a
/// zero-length success would rerun the rule forever.
#[inline]
fn inline_progress(index: usize, src: &str, start: usize, pos: usize, pos_max: usize, len: usize) {
    assert!(
        len > 0
            && pos
                .checked_add(len)
                .is_some_and(|end| end > start && end <= pos_max && src.get(pos..end).is_some()),
        "inline rule {index} reported invalid run length {len} at {pos} (started at {start})"
    );
}

#[cfg(test)]
mod tests;
