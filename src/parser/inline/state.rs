//! Inline parsing state, source mapping, and nested parse sessions.

use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell, RefMut};
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use super::{InlineRunRunner, RuleSet, ScanHook};
use crate::MarkdownIt;
use crate::common::extset::{InlineRootExtSet, RootExtSet};
use crate::document::{Document, NodeChildren, NodeId, Text};

const STACK_RED_ZONE: usize = 64 * 1024;
const STACK_GROW_SIZE: usize = 1024 * 1024;

// TODO: adjust API visibility

/// Hooks selected once per full source and shared by child sessions.
type ScanHookCache<'a> = Cow<'a, OnceCell<Vec<ScanHook>>>;

/// Lazily initialized scan cache and preflight flag shared across a root inline
/// session and its children.
#[derive(Clone, Default)]
struct SharedScanSlot {
    preflight_seen: Cell<bool>,
    cache: OnceCell<Rc<RefCell<ScanLimitCache>>>,
}

impl SharedScanSlot {
    fn from_cache(cache: Rc<RefCell<ScanLimitCache>>) -> Self {
        Self {
            preflight_seen: Cell::new(true),
            cache: OnceCell::from(cache),
        }
    }
}

type SharedScanCache<'a> = Cow<'a, SharedScanSlot>;

#[cold]
#[inline(never)]
fn new_scan_limit_cache() -> Rc<RefCell<ScanLimitCache>> {
    Rc::new(RefCell::new(ScanLimitCache::default()))
}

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

    /// Counter used to disable inline linkifier execution
    /// inside raw html and markdown links.
    pub(crate) link_level: i32,

    /// Nesting depth of Markdown link labels (for `in_link()`).
    pub(crate) markdown_link_depth: u32,

    /// Clamped non-negative nesting depth of raw HTML `<a>` tags (for `in_link()`).
    pub(crate) html_link_depth: u32,

    /// When set, the bracket-based link rules decline to match. Full-link
    /// label scanning handles `[` / `![` itself so it never re-enters the
    /// whole inline dispatcher.
    pub(crate) suppress_bracket_links: bool,

    /// When set, inline container rules decline to match during pair probing.
    pub(crate) suppress_inline_containers: bool,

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

pub(crate) struct ChildSession<'a> {
    pub(crate) source: &'a str,
    pub(crate) state: InlineState<'a>,
}

impl<'a> InlineState<'a> {
    /// The unconsumed inline source visible to the current rule.
    pub fn remaining(&self) -> &str {
        &self.src[self.pos..self.pos_max]
    }

    /// The already-consumed inline source within the active session window,
    /// immediately preceding [`remaining`](Self::remaining).
    pub fn before(&self) -> &str {
        &self.src[self.pos_min..self.pos]
    }

    /// The character immediately preceding the current cursor within the active
    /// session window, or `None` at the start of the window.
    pub fn prev_char(&self) -> Option<char> {
        self.before().chars().next_back()
    }

    /// Borrow the current source window and document independently.
    pub fn remaining_and_document(&mut self) -> (&str, &mut Document) {
        (&self.src[self.pos..self.pos_max], &mut *self.document)
    }

    /// Parser instance that owns this inline rule.
    pub fn markdown_it(&self) -> &'a MarkdownIt {
        self.md
    }

    /// Whether the current inline session is nested inside a Markdown link
    /// label or an open raw HTML anchor tag (used to prevent nested anchors).
    pub fn in_link(&self) -> bool {
        self.markdown_link_depth > 0 || self.html_link_depth > 0
    }

    /// Document-wide extensions collected during block parsing (for example
    /// [`ReferenceMap`](crate::reference::ReferenceMap)), if available.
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
    pub fn shared_ext(&self) -> RefMut<'_, InlineRootExtSet> {
        RefMut::map(self.scan_limit_cache().borrow_mut(), |cache| &mut cache.ext)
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
    pub fn nodes(&self) -> &[NodeId] {
        &self.nodes
    }

    /// Parse a byte range relative to `remaining()` as independent children.
    ///
    /// Preserves whitespace and original source coordinates. Returns `None` for
    /// reversed, out-of-bounds, or non-UTF-8-boundary ranges. An empty valid range
    /// returns an empty vector. Parent cursor and scratch are unchanged; children
    /// are allocated in the shared arena. Children finish local cleanup before
    /// returning; document-level core transformations run later. At the nesting
    /// limit, the child range is emitted as literal text without running rules.
    pub fn parse_subrange(&mut self, range: Range<usize>) -> Option<Vec<NodeId>> {
        self.parse_child_at(range, self.depth.saturating_add(1), self.link_level, |_| {})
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
            self.link_level.saturating_add(1),
            |child| {
                child.markdown_link_depth = child.markdown_link_depth.saturating_add(1);
            },
        )
        .map(NodeChildren::into_vec)
    }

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
                let text = document.create_node(Self::owned_text(src, start, end));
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
            link_level: 0,
            markdown_link_depth: 0,
            html_link_depth: 0,
            suppress_bracket_links: false,
            suppress_inline_containers: false,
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

    /// Append a node accumulated by this inline session.
    pub(crate) fn push_node(&mut self, node: NodeId) {
        self.nodes.push(node);
    }

    /// Detach every node at or past `at`, returning them in order.
    pub(crate) fn split_off_nodes(&mut self, at: usize) -> NodeChildren {
        self.nodes.split_off(at)
    }

    /// Parse `range` as a child session with explicit nesting and link levels.
    ///
    /// Runs directly so extensions installed by `configure` survive.
    pub(crate) fn parse_child_at(
        &mut self,
        range: Range<usize>,
        depth: u32,
        link_level: i32,
        configure: impl FnOnce(&mut InlineState<'_>),
    ) -> Option<NodeChildren> {
        let mut child = self.child_state_at(range, depth, link_level)?;
        configure(&mut child);
        Some(child.run_child_session())
    }

    /// Create a child state over `range` that consumes one nesting level.
    ///
    /// The child starts with fresh scratch, nodes and pending text.
    #[cfg(test)]
    pub(crate) fn child_state(&mut self, range: Range<usize>) -> Option<InlineState<'_>> {
        self.child_state_at(range, self.depth.saturating_add(1), self.link_level)
    }

    /// Create a child state with explicit nesting and link levels.
    pub(crate) fn child_state_at(
        &mut self,
        range: Range<usize>,
        depth: u32,
        link_level: i32,
    ) -> Option<InlineState<'_>> {
        self.child_session_at(range, depth, link_level)
            .map(|session| session.state)
    }

    /// Like [`child_state_at`](Self::child_state_at), but returns the source
    /// window too.
    pub(crate) fn child_session_at(
        &mut self,
        range: Range<usize>,
        depth: u32,
        link_level: i32,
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
            link_level,
            markdown_link_depth: self.markdown_link_depth,
            html_link_depth: self.html_link_depth,
            suppress_bracket_links: self.suppress_bracket_links,
            suppress_inline_containers: self.suppress_inline_containers,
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

    pub(in crate::parser::inline) fn document_and_nodes_mut(
        &mut self,
    ) -> (&mut Document, &mut NodeChildren) {
        (self.document, &mut self.nodes)
    }

    /// Disable containers and switch to probe-scoped caches shared across
    /// pair probes.
    pub(in crate::parser::inline) fn suppress_containers_for_probe(&mut self) {
        if !self.suppress_inline_containers {
            let cache = self
                .scan_limit_cache()
                .borrow_mut()
                .container_probe
                .get_or_insert_with(new_scan_limit_cache)
                .clone();
            self.scan_limit_cache = Cow::Owned(SharedScanSlot::from_cache(cache));
            self.suppress_inline_containers = true;
        }
    }

    #[inline]
    pub(in crate::parser::inline) fn scan_limit_cache(&self) -> &Rc<RefCell<ScanLimitCache>> {
        self.scan_limit_cache
            .cache
            .get_or_init(new_scan_limit_cache)
    }

    #[inline]
    pub(in crate::parser::inline) fn scan_limit_cache_if_init(
        &self,
    ) -> Option<&Rc<RefCell<ScanLimitCache>>> {
        self.scan_limit_cache.cache.get()
    }

    /// Whether link preflight should scan directly with `memchr` instead of
    /// initializing the source-wide indexed cache. Marks the first preflight
    /// in the shared scan slot so repeated probes on long sources build the
    /// index once.
    #[inline]
    pub(in crate::parser::inline) fn try_direct_link_preflight(&self) -> bool {
        if self.scan_limit_cache.cache.get().is_some() {
            return false;
        }
        let first = !self.scan_limit_cache.preflight_seen.replace(true);
        first || self.src.len() <= 256
    }

    /// Advance over one checked span without emitting nodes and without
    /// consulting any scan cache or truncation history.
    ///
    /// Link label scanning uses this on an isolated child state. Bracket link
    /// rules decline to match while `suppress_bracket_links` is set, so the
    /// link scanner owns nested link/image decisions instead of recursing
    /// through the normal dispatcher.
    pub(in crate::parser::inline) fn probe_token(&mut self) -> Option<usize> {
        self.probe_token_inner(None, |source| source.len())
            .map(|(len, _)| len)
    }

    /// Like [`probe_token`](Self::probe_token), but bounds literal-text scans to
    /// `max_literal_len` bytes of [`remaining`](Self::remaining) so bytes past
    /// the limit are never re-scanned; opaque constructs still see the full
    /// window.
    pub(in crate::parser::inline) fn probe_token_with_literal_limit(
        &mut self,
        max_literal_len: usize,
    ) -> Option<usize> {
        let limit = self.pos.saturating_add(max_literal_len).min(self.pos_max);
        debug_assert!(self.src.is_char_boundary(limit));
        self.probe_token_inner(Some(limit), |source| source.len())
            .map(|(len, _)| len)
    }

    /// Like [`probe_token`](Self::probe_token), but stops literal text at the
    /// offset returned by `literal_length`; opaque rules keep their full span.
    /// Also reports whether every attempted rule permits reuse of the result
    /// in pair probes, including rules that declined to match.
    pub(in crate::parser::inline) fn probe_token_until(
        &mut self,
        literal_length: impl FnOnce(&str) -> usize,
    ) -> Option<(usize, bool)> {
        self.probe_token_inner(None, literal_length)
    }

    #[inline]
    fn probe_token_inner(
        &mut self,
        literal_max: Option<usize>,
        literal_length: impl FnOnce(&str) -> usize,
    ) -> Option<(usize, bool)> {
        if self.pos == self.pos_max {
            return None;
        }

        let marker = self.remaining().chars().next().unwrap();
        let mut reusable = true;
        let ruleset = self.ruleset;
        for &rule_index in ruleset.rules.candidates(marker) {
            let entry = &ruleset.rules.entries[rule_index];
            reusable &= entry.pair_probe_reusable;
            let saved_pos_max = self.pos_max;
            if entry.literal
                && let Some(limit) = literal_max
                && limit < self.pos_max
            {
                self.pos_max = limit;
            }
            let check = |state: &mut InlineState<'_>| entry.check.call(state);
            #[cfg(debug_assertions)]
            let matched = super::validation::check_inline(self, rule_index, check);
            #[cfg(not(debug_assertions))]
            let matched = check(self);
            self.pos_max = saved_pos_max;

            if let Some(mut len) = matched {
                check_progress(rule_index, self.remaining(), len);
                // Only literal text may be shortened; opaque constructs need
                // the full window.
                if let Some((start, end)) = self.pending_text
                    && entry.literal
                    && end == self.pos + len
                {
                    let bounded = literal_length(&self.src[self.pos..end]);
                    assert!(bounded > 0 && bounded <= len);
                    assert!(self.src.is_char_boundary(self.pos + bounded));
                    len = bounded;
                    self.pending_text = Some((start, self.pos + len));
                } else {
                    self.pending_text = None;
                }
                self.pos += len;
                return Some((len, reusable));
            }
        }

        let len = marker.len_utf8();
        self.advance_probe(len, true);
        Some((len, reusable))
    }

    /// Advance over a matched opaque inline construct at the cursor, if any.
    ///
    /// Same dispatch as [`probe_token`](Self::probe_token), but literal-text
    /// matches are declined so a boundary scanner can tell a construct apart
    /// from ordinary text without moving the cursor on failure.
    pub(in crate::parser::inline) fn probe_opaque_token(&mut self) -> Option<usize> {
        if self.pos == self.pos_max {
            return None;
        }

        let marker = self.remaining().chars().next().unwrap();
        let ruleset = self.ruleset;
        for &rule_index in ruleset.rules.candidates(marker) {
            let entry = &ruleset.rules.entries[rule_index];
            if entry.literal {
                continue;
            }

            let check = |state: &mut InlineState<'_>| entry.check.call(state);
            #[cfg(debug_assertions)]
            let matched = super::validation::check_inline(self, rule_index, check);
            #[cfg(not(debug_assertions))]
            let matched = check(self);

            if let Some(len) = matched {
                check_progress(rule_index, self.remaining(), len);
                self.pending_text = None;
                self.pos += len;
                return Some(len);
            }
        }

        None
    }

    /// Advance syntax owned by a boundary scanner, retaining literal runs but
    /// ending them at opaque constructs. Session scratch remains available to
    /// subsequent checks (notably the code-span search cache).
    pub(in crate::parser::inline) fn advance_probe(&mut self, len: usize, literal: bool) {
        if literal {
            self.push_text(self.pos, self.pos + len);
        } else {
            self.pending_text = None;
        }
        self.pos += len;
    }

    /// Advance over one checked span without emitting nodes, for boundary scans.
    pub(crate) fn skip_token(&mut self) -> Option<usize> {
        // Avoid `stacker::maybe_grow`: passing the check body as a closure lets
        // LLVM outline the closure and inline `stacker::grow` into hot callers.
        if !stacker::remaining_stack().is_some_and(|bytes| bytes >= STACK_RED_ZONE) {
            return self.skip_token_on_new_stack();
        }
        self.skip_token_inner()
    }

    #[cold]
    #[inline(never)]
    fn skip_token_on_new_stack(&mut self) -> Option<usize> {
        stacker::grow(STACK_GROW_SIZE, || self.skip_token_inner())
    }

    pub(crate) fn trailing_text(&self) -> &str {
        self.pending_text
            .map_or("", |(start, end)| &self.src[start..end])
    }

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

    /// Whether a source-wide special scan has been abandoned.
    #[inline]
    pub(crate) fn special_scan_disabled(&self) -> bool {
        self.scan_limit_cache_if_init()
            .is_some_and(|cache| cache.borrow().special_scan_disabled)
    }

    /// Mark source-wide special scans as abandoned.
    pub(crate) fn disable_special_scan(&self) {
        self.scan_limit_cache().borrow_mut().special_scan_disabled = true;
    }

    pub(super) fn scan_hooks(&self) -> &[ScanHook] {
        self.scan_hooks
            .get_or_init(|| super::select_scan_hooks(self.md, &self.src))
    }

    /// Run this child session to completion and return its nodes.
    ///
    /// Uses session cleanup and a fresh stack segment.
    fn run_child_session(&mut self) -> NodeChildren {
        if !stacker::remaining_stack().is_some_and(|bytes| bytes >= STACK_RED_ZONE) {
            return self.run_child_session_on_new_stack();
        }
        self.run_child_session_body()
    }

    #[cold]
    #[inline(never)]
    fn run_child_session_on_new_stack(&mut self) -> NodeChildren {
        stacker::grow(STACK_GROW_SIZE, || self.run_child_session_body())
    }

    #[inline(always)]
    fn run_child_session_body(&mut self) -> NodeChildren {
        self.tokenize();
        self.finish()
    }

    fn owned_text(mut content: String, start: usize, end: usize) -> Text {
        content.truncate(end);
        if start != 0 {
            content.drain(..start);
        }
        Text::from_string_buffer(content)
    }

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
                let rule = &rules.entries[index];
                let run = |state: &mut InlineState<'_>| match &rule.run {
                    InlineRunRunner::Static(run) => run(state),
                    InlineRunRunner::Dynamic(run) => run(state),
                };
                let start = self.pos;

                // additional checks
                #[cfg(debug_assertions)]
                let result = super::validation::run_inline(self, index, run);

                // normal, faster
                #[cfg(not(debug_assertions))]
                let result = run(self);

                if let Some(result) = result {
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

    #[inline(always)]
    fn skip_token_inner(&mut self) -> Option<usize> {
        if self.pos == self.pos_max {
            return None;
        }

        let span = (self.pos, self.pos_max);
        let truncated = if self.depth > self.md.max_nesting {
            // At the nesting limit every scan is treated as truncated; record it
            // so later scans over the same window see the same cutoff.
            self.scan_limit_cache().borrow_mut().truncated.insert(span);
            true
        } else {
            self.scan_limit_cache_if_init()
                .is_some_and(|cache| cache.borrow().truncated.contains(&span))
        };
        if truncated {
            let len = self.pos_max - self.pos;
            self.pending_text = Some((self.pos, self.pos_max));
            self.pos += len;
            return Some(len);
        }

        let marker = self.remaining().chars().next().unwrap();
        let ruleset = self.ruleset;
        for &rule_index in ruleset.rules.candidates(marker) {
            let entry = &ruleset.rules.entries[rule_index];
            let check = |state: &mut InlineState<'_>| entry.check.call(state);

            #[cfg(debug_assertions)]
            let matched = super::validation::check_inline(self, rule_index, check);
            #[cfg(not(debug_assertions))]
            let matched = check(self);

            if let Some(len) = matched {
                check_progress(rule_index, self.remaining(), len);
                // Extend the pending text when the match is contiguous;
                // otherwise start an opaque token.
                if self
                    .pending_text
                    .is_none_or(|(_, end)| end != self.pos + len)
                {
                    self.pending_text = None;
                }
                self.pos += len;
                return Some(len);
            }
        }

        let len = marker.len_utf8();
        self.pending_text = Some((
            self.pending_text.map_or(self.pos, |(start, _)| start),
            self.pos + len,
        ));
        self.pos += len;

        Some(len)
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
                let text = self
                    .document
                    .create_node(Self::owned_text(content, start, end));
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

#[derive(Debug, Default)]
struct FinishCallbacks(Vec<fn(&mut InlineState<'_>)>);

/// Per-inline state shared by nested boundary scans.
///
/// Holds the link recognizer's pure result cache, source-wide raw-marker
/// indexes, and the nesting cutoffs that later probes must observe. The window
/// end is part of every cutoff key so a truncated subrange does not affect a
/// scan over a different range.
#[derive(Debug, Default)]
pub(in crate::parser::inline) struct ScanLimitCache {
    /// Recognition context for probes with containers disabled.
    container_probe: Option<Rc<RefCell<ScanLimitCache>>>,
    /// Whether an unterminated construct disabled source-wide scans.
    special_scan_disabled: bool,
    pub(in crate::parser::inline) link_scan: super::helpers::full_link::LinkScanCache,
    pub(in crate::parser::inline) pair_scan: super::helpers::paired_span::PairScanCache,
    link_close_positions: Option<Vec<usize>>,
    link_target_positions: Option<Vec<usize>>,
    truncated: HashSet<(usize, usize)>,
    /// Extension caches shared by sessions over the same source.
    ext: InlineRootExtSet,
}

impl ScanLimitCache {
    /// Whether a raw `]` exists in `start..end`. Built once per inline source.
    pub(in crate::parser::inline) fn has_link_close(
        &mut self,
        source: &str,
        start: usize,
        end: usize,
    ) -> bool {
        let positions = self
            .link_close_positions
            .get_or_insert_with(|| memchr::memchr_iter(b']', source.as_bytes()).collect());
        let next = positions.partition_point(|&pos| pos < start);
        positions.get(next).is_some_and(|&pos| pos < end)
    }

    /// Whether a raw `(` exists in `start..end`. Built once per inline source.
    pub(in crate::parser::inline) fn has_link_target(
        &mut self,
        source: &str,
        start: usize,
        end: usize,
    ) -> bool {
        let positions = self
            .link_target_positions
            .get_or_insert_with(|| memchr::memchr_iter(b'(', source.as_bytes()).collect());
        let next = positions.partition_point(|&pos| pos < start);
        positions.get(next).is_some_and(|&pos| pos < end)
    }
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

/// Assert that a successful check consumes a non-empty, in-bounds UTF-8 span.
#[inline]
fn check_progress(index: usize, remaining: &str, len: usize) {
    assert!(
        len > 0 && remaining.get(..len).is_some(),
        "inline rule {index} reported invalid check length {len}"
    );
}

#[cfg(test)]
mod tests;
