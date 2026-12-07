//! Block parsing state and execution.

use std::ops::Range;

use super::{BlockRuleFns, LineOffset, build_line_offsets};
use crate::MarkdownIt;
use crate::common::extset::RootExtSet;
use crate::document::{Document, NodeId};
use crate::parser::pipeline::PendingInline;

const STACK_RED_ZONE: usize = 64 * 1024;
const STACK_GROW_SIZE: usize = 1024 * 1024;

/// Active interruption check context on [`BlockState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlockInterrupt {
    /// Not inside a specialized interruption check.
    None,
    /// Checking whether a line interrupts a paragraph continuation (also used
    /// by Setext heading scanning).
    Paragraph,
    /// Checking whether a line interrupts a lazy blockquote continuation.
    Blockquote,
}

/// Outcome of tokenizing a nested block line range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NestedBlockStop {
    /// Every line in the requested range was processed.
    Completed,
    /// Tokenization stopped early at the given absolute line index because its
    /// indentation fell below the active container's [`BlockState::block_indent`].
    Outdented(usize),
    /// Tokenization hit [`MarkdownIt::max_nesting`] and skipped the remaining
    /// lines in the window.
    NestingLimit,
}

/// State passed to block rules while building block nodes directly.
pub struct BlockState<'a> {
    /// Markdown source.
    pub(crate) src: &'a str,

    /// Link to the parser instance.
    pub(crate) md: &'a MarkdownIt,

    /// Start/end/etc. positions for each source line.
    pub(crate) line_offsets: Vec<LineOffset>,

    /// Current line index.
    pub(crate) line: usize,

    /// Minimum allowed line index for the active block window.
    pub(crate) line_min: usize,

    /// Maximum allowed line index.
    pub(crate) line_max: usize,

    /// Current block content indent.
    pub(crate) blk_indent: usize,

    /// Current node, block rules add children to it.
    pub(crate) node: NodeId,

    /// Arena receiving parsed nodes.
    pub document: &'a mut Document,

    /// Whether there are no empty lines between paragraphs.
    pub(crate) tight: bool,

    /// Indent of the current list block.
    pub(crate) list_indent: Option<u32>,

    /// Current nesting level, incremented by recursive block rules.
    pub(crate) level: u32,

    /// Active interruption check context, set while testing terminating rules.
    pub(crate) interrupt: BlockInterrupt,

    /// Cross-block storage shared with inline parsing (e.g. link references).
    pub(crate) root_ext: RootExtSet,

    /// Whether source byte offsets in `src` correspond to `document.source()`.
    /// Disabled for synthesized nested sources parsed via [`Self::tokenize_nested_str`].
    #[cfg(feature = "sourcemap")]
    record_sourcemap: bool,

    /// Exact `content_indent` values for lines stripped with an indent above
    /// `LineOffset::MAX_INLINE_CONTENT_INDENT` (up to `i32::MAX`). Always `None`
    /// for ordinary documents.
    overflow_content_indents: Option<Vec<(usize, usize)>>,

    rules: &'a [BlockRuleFns],
}

impl<'a> BlockState<'a> {
    pub(in crate::parser) fn new(
        src: &'a str,
        md: &'a MarkdownIt,
        rules: &'a [BlockRuleFns],
        document: &'a mut Document,
    ) -> Self {
        let line_offsets = build_line_offsets(src);
        let line_max = line_offsets.len();
        Self {
            src,
            md,
            line_offsets,
            line: 0,
            line_min: 0,
            line_max,
            blk_indent: 0,
            node: document.root(),
            document,
            tight: false,
            list_indent: None,
            level: 0,
            interrupt: BlockInterrupt::None,
            root_ext: RootExtSet::new(),
            #[cfg(feature = "sourcemap")]
            record_sourcemap: true,
            overflow_content_indents: None,
            rules,
        }
    }

    /// Generate tokens for input range.
    pub(in crate::parser) fn tokenize(&mut self) -> NestedBlockStop {
        // Avoid `stacker::maybe_grow`: passing the loop body as a closure lets
        // LLVM outline the closure and inline `stacker::grow` into hot callers.
        if !stacker::remaining_stack().is_some_and(|bytes| bytes >= STACK_RED_ZONE) {
            return self.tokenize_on_new_stack();
        }
        self.tokenize_body()
    }

    #[cold]
    #[inline(never)]
    fn tokenize_on_new_stack(&mut self) -> NestedBlockStop {
        stacker::grow(STACK_GROW_SIZE, || self.tokenize_body())
    }

    #[inline(always)]
    fn tokenize_body(&mut self) -> NestedBlockStop {
        let mut has_empty_lines = false;
        let rules = self.rules;

        while self.line < self.line_max {
            self.line = self.skip_empty_lines(self.line);
            if self.line >= self.line_max {
                break;
            }

            // Termination condition for nested calls, used by blockquotes & lists.
            if self.line_indent(self.line) < 0 {
                return NestedBlockStop::Outdented(self.line);
            }

            // If nesting level exceeded, skip the tail.
            if self.level >= self.md.max_nesting {
                self.line = self.line_max;
                return NestedBlockStop::NestingLimit;
            }

            let mut matched = None;
            for (index, &(_, run)) in rules.iter().enumerate() {
                let start = self.line;

                // additional checks
                #[cfg(debug_assertions)]
                let result = super::validation::run_block(self, index, run);

                // normal, faster
                #[cfg(not(debug_assertions))]
                let result = run(self);

                if let Some(result) = result {
                    block_progress(
                        index,
                        start,
                        self.line,
                        self.line_max,
                        self.line_offsets.len(),
                        result.1,
                    );
                    matched = Some(result);
                    break;
                }
            }

            if let Some((node, len)) = matched {
                self.line += len;
                if let Some(node) = node {
                    #[cfg(feature = "sourcemap")]
                    {
                        let srcmap = self.get_map(self.line - len, self.line - 1);
                        self.document.node_mut(node).set_srcmap(srcmap);
                    }

                    self.document.push_child(self.node, node);
                }
            } else {
                #[cfg(feature = "sourcemap")]
                let start = self.line_offsets[self.line].first_nonspace();
                let line = self.get_line(self.line);
                let mut content = String::with_capacity(line.len() + 1);
                content.push_str(line);
                content.push('\n');

                #[cfg(feature = "sourcemap")]
                let mapping = if self.record_sourcemap {
                    vec![(0, start)]
                } else {
                    Vec::new()
                };
                #[cfg(not(feature = "sourcemap"))]
                let mapping = crate::parser::inline::InlineMapping;

                let pending = self.pending_inline(content, mapping);
                self.document.push_child(self.node, pending);
                self.line += 1;
            }

            // Set `tight` if we had an empty line before current tag.
            self.tight = !has_empty_lines;

            if self.is_empty(self.line - 1) {
                has_empty_lines = true;
            }

            if self.line < self.line_max && self.is_empty(self.line) {
                has_empty_lines = true;
                self.line += 1;
            }
        }

        NestedBlockStop::Completed
    }

    /// Complete normalized Markdown source.
    pub fn source(&self) -> &'a str {
        self.src
    }

    /// Parser instance that owns this block rule.
    pub fn markdown_it(&self) -> &'a MarkdownIt {
        self.md
    }

    /// Absolute index of the current line within the active block window.
    pub fn line(&self) -> usize {
        self.line
    }

    /// Inclusive lower bound (absolute line index) of the active block window.
    pub fn line_min(&self) -> usize {
        self.line_min
    }

    /// Exclusive upper bound (absolute line index) of the active block window.
    pub fn line_max(&self) -> usize {
        self.line_max
    }

    /// Active container indentation width in columns.
    pub fn block_indent(&self) -> usize {
        self.blk_indent
    }

    /// Parent node currently receiving block children.
    pub fn parent_node(&self) -> NodeId {
        self.node
    }

    /// Cross-block extension storage shared with inline parsing.
    pub fn root_ext(&self) -> &RootExtSet {
        &self.root_ext
    }

    /// Mutable access to cross-block extension storage.
    pub fn root_ext_mut(&mut self) -> &mut RootExtSet {
        &mut self.root_ext
    }

    /// Tokenize the contents of a nested block container.
    ///
    /// Block rules that recursively invoke the block parser must use this
    /// method so [`MarkdownIt::max_nesting`] can stop excessively deep input.
    pub(crate) fn tokenize_nested(&mut self) {
        let old_level = self.level;
        self.level = self.level.saturating_add(1);
        let _ = self.tokenize();
        self.level = old_level;
    }

    /// Tokenize absolute `lines` as nested block children of `parent`, keeping
    /// the current [`block_indent`](Self::block_indent).
    ///
    /// Returns `None` without changing state if `lines` is reversed or lies
    /// outside [`line_min`](Self::line_min)`..`[`line_max`](Self::line_max).
    /// Restores cursor, window bounds, parent node, indentation, nesting depth,
    /// and paragraph tightness afterward, including on unwind; writes already
    /// committed to [`document`](Self::document) or [`root_ext`](Self::root_ext)
    /// can survive an unwind.
    pub fn tokenize_nested_range(
        &mut self,
        parent: NodeId,
        lines: Range<usize>,
    ) -> Option<NestedBlockStop> {
        let indent = self.blk_indent;
        self.tokenize_nested_range_with_indent(parent, lines, indent)
    }

    /// Like [`tokenize_nested_range`](Self::tokenize_nested_range), but parses
    /// the nested body with explicit container indentation `indent`.
    ///
    /// Returns `None` without changing state if `lines` is invalid or `indent`
    /// exceeds `i32::MAX as usize`.
    pub fn tokenize_nested_range_with_indent(
        &mut self,
        parent: NodeId,
        lines: Range<usize>,
        indent: usize,
    ) -> Option<NestedBlockStop> {
        if lines.start < self.line_min
            || lines.start > lines.end
            || lines.end > self.line_max
            || i32::try_from(indent).is_err()
        {
            return None;
        }
        struct NestedRangeGuard<'s, 'a> {
            state: &'s mut BlockState<'a>,
            old_node: NodeId,
            old_line: usize,
            old_line_min: usize,
            old_line_max: usize,
            old_blk_indent: usize,
            old_level: u32,
            old_tight: bool,
        }
        impl Drop for NestedRangeGuard<'_, '_> {
            fn drop(&mut self) {
                self.state.node = self.old_node;
                self.state.line = self.old_line;
                self.state.line_min = self.old_line_min;
                self.state.line_max = self.old_line_max;
                self.state.blk_indent = self.old_blk_indent;
                self.state.level = self.old_level;
                self.state.tight = self.old_tight;
            }
        }

        let guard = NestedRangeGuard {
            old_node: self.node,
            old_line: self.line,
            old_line_min: self.line_min,
            old_line_max: self.line_max,
            old_blk_indent: self.blk_indent,
            old_level: self.level,
            old_tight: self.tight,
            state: self,
        };
        guard.state.node = parent;
        guard.state.line = lines.start;
        guard.state.line_min = lines.start;
        guard.state.line_max = lines.end;
        guard.state.blk_indent = indent;
        guard.state.level = guard.old_level.saturating_add(1);
        Some(guard.state.tokenize())
    }

    /// Like [`tokenize_nested_range_with_indent`](Self::tokenize_nested_range_with_indent),
    /// but lets `strip_prefix(line, self.get_line(line))` return `Some(bytes)`
    /// to strip a leading prefix from selected lines before nested parsing.
    ///
    /// Stripped lines start at column `indent` (with remaining leading
    /// whitespace counted as extra indentation). Returns `None` without
    /// changing state if `lines`, `indent`, or any returned byte count is
    /// invalid.
    pub fn tokenize_nested_range_with_prefix(
        &mut self,
        parent: NodeId,
        lines: Range<usize>,
        indent: usize,
        mut strip_prefix: impl FnMut(usize, &str) -> Option<usize>,
    ) -> Option<NestedBlockStop> {
        if lines.start < self.line_min
            || lines.start > lines.end
            || lines.end > self.line_max
            || i32::try_from(indent).is_err()
        {
            return None;
        }

        let mut updates: Vec<(usize, LineOffset)> = Vec::new();
        let mut overflow_updates: Vec<(usize, usize)> = Vec::new();
        for line in lines.clone() {
            let text = self.get_line(line);
            let Some(strip_bytes) = strip_prefix(line, text) else {
                continue;
            };

            let _ = text.get(..strip_bytes)?;
            let offsets = &self.line_offsets[line];
            let new_content_start = offsets.first_nonspace() + strip_bytes;

            let line_slice = &self.src[offsets.line_start()..offsets.line_end()];
            let (extra_indent, rel_first_nonspace) = super::find_indent_of_from_column(
                line_slice,
                new_content_start - offsets.line_start(),
                indent,
            );
            let new_indent_nonspace = i32::try_from(indent.checked_add(extra_indent)?).ok()?;

            let mut updated = *offsets;
            updated.set_content_start(new_content_start);
            if !updated.set_content_indent_inline(indent) {
                overflow_updates.push((line, indent));
            }
            updated.set_first_nonspace(offsets.line_start() + rel_first_nonspace);
            updated.indent_nonspace = new_indent_nonspace;
            updated.set_tab_offset(0);
            updates.push((line, updated));
        }

        struct NestedPrefixGuard<'s, 'a> {
            state: &'s mut BlockState<'a>,
            old_node: NodeId,
            old_line: usize,
            old_line_min: usize,
            old_line_max: usize,
            old_blk_indent: usize,
            old_level: u32,
            old_tight: bool,
            saved_lines: Vec<(usize, LineOffset)>,
            saved_overflow_len: usize,
        }
        impl Drop for NestedPrefixGuard<'_, '_> {
            fn drop(&mut self) {
                for (line, old_offset) in self.saved_lines.drain(..).rev() {
                    self.state.line_offsets[line] = old_offset;
                }
                if self.saved_overflow_len == 0 {
                    self.state.overflow_content_indents = None;
                } else if let Some(entries) = self.state.overflow_content_indents.as_mut() {
                    entries.truncate(self.saved_overflow_len);
                }
                self.state.node = self.old_node;
                self.state.line = self.old_line;
                self.state.line_min = self.old_line_min;
                self.state.line_max = self.old_line_max;
                self.state.blk_indent = self.old_blk_indent;
                self.state.level = self.old_level;
                self.state.tight = self.old_tight;
            }
        }

        let saved_overflow_len = self.overflow_content_indents.as_ref().map_or(0, Vec::len);
        if !overflow_updates.is_empty() {
            self.overflow_content_indents
                .get_or_insert_with(Vec::new)
                .extend(overflow_updates);
        }

        let mut saved_lines = Vec::with_capacity(updates.len());
        for (line, updated) in updates {
            let old = std::mem::replace(&mut self.line_offsets[line], updated);
            saved_lines.push((line, old));
        }

        let guard = NestedPrefixGuard {
            old_node: self.node,
            old_line: self.line,
            old_line_min: self.line_min,
            old_line_max: self.line_max,
            old_blk_indent: self.blk_indent,
            old_level: self.level,
            old_tight: self.tight,
            saved_lines,
            saved_overflow_len,
            state: self,
        };
        guard.state.node = parent;
        guard.state.line = lines.start;
        guard.state.line_min = lines.start;
        guard.state.line_max = lines.end;
        guard.state.blk_indent = indent;
        guard.state.level = guard.old_level.saturating_add(1);
        Some(guard.state.tokenize())
    }

    /// Parse synthesized block source `src` as nested block children of `parent`.
    ///
    /// Runs the active parser's block rule chain against `src` inside the same
    /// [`Document`] and shared [`RootExtSet`], consuming one nesting level from
    /// [`MarkdownIt::max_nesting`]. Any `PendingInline` nodes emitted under
    /// `parent` are resolved normally during inline parsing.
    ///
    /// NUL bytes in `src` are normalized to U+FFFD. Because `src` does not
    /// share byte coordinates with the outer document source, nodes produced by this
    /// call have no source maps even when the `sourcemap` feature is enabled.
    ///
    /// # Panics
    ///
    /// Panics if the normalized `src` exceeds `u32::MAX` bytes (4 GiB) or if a
    /// line's tab-expanded indentation exceeds `i32::MAX` columns.
    pub fn tokenize_nested_str(&mut self, parent: NodeId, src: &str) -> NestedBlockStop {
        let normalized = crate::markdown_it::normalize_input(src);
        let line_offsets = build_line_offsets(normalized.as_ref());
        let line_max = line_offsets.len();

        struct RootExtRestore<'s, 'a> {
            parent_root_ext: &'s mut RootExtSet,
            child: BlockState<'a>,
        }
        impl Drop for RootExtRestore<'_, '_> {
            fn drop(&mut self) {
                *self.parent_root_ext = std::mem::take(&mut self.child.root_ext);
            }
        }

        let moved_root_ext = std::mem::take(&mut self.root_ext);
        let child = BlockState {
            src: normalized.as_ref(),
            md: self.md,
            line_offsets,
            line: 0,
            line_min: 0,
            line_max,
            blk_indent: 0,
            node: parent,
            document: self.document,
            tight: false,
            list_indent: None,
            level: self.level.saturating_add(1),
            interrupt: BlockInterrupt::None,
            root_ext: moved_root_ext,
            #[cfg(feature = "sourcemap")]
            record_sourcemap: false,
            overflow_content_indents: None,
            rules: self.rules,
        };
        let mut restore = RootExtRestore {
            parent_root_ext: &mut self.root_ext,
            child,
        };
        restore.child.tokenize()
    }

    /// Run every block rule's check at the current line without consuming it;
    /// returns `true` if any rule matches.
    pub fn test_rules_at_line(&mut self) -> bool {
        let rules = self.rules;
        for (index, &(check, _)) in rules.iter().enumerate() {
            // debug checks
            #[cfg(debug_assertions)]
            let matched = super::validation::check_block(self, index, check);

            #[cfg(not(debug_assertions))]
            let matched = {
                let _ = index;
                check(self)
            };
            if matched.is_some() {
                return true;
            }
        }
        false
    }

    /// Return the active interruption check context.
    pub fn interrupt(&self) -> BlockInterrupt {
        self.interrupt
    }

    /// Run every block rule's check at absolute line index `line` under the
    /// given interruption context without consuming the line.
    ///
    /// Returns `false` if `line` lies outside
    /// [`line_min`](Self::line_min)`..`[`line_max`](Self::line_max) or no rule
    /// matches. Restores both [`line`](Self::line) and the previous interruption
    /// context afterward, including on unwind.
    pub fn test_rules_at_with_interrupt(&mut self, line: usize, interrupt: BlockInterrupt) -> bool {
        if line < self.line_min || line >= self.line_max {
            return false;
        }

        struct InterruptGuard<'s, 'a> {
            state: &'s mut BlockState<'a>,
            old_line: usize,
            old_interrupt: BlockInterrupt,
        }
        impl Drop for InterruptGuard<'_, '_> {
            fn drop(&mut self) {
                self.state.line = self.old_line;
                self.state.interrupt = self.old_interrupt;
            }
        }

        let guard = InterruptGuard {
            old_line: self.line,
            old_interrupt: self.interrupt,
            state: self,
        };
        guard.state.line = line;
        guard.state.interrupt = interrupt;
        guard.state.test_rules_at_line()
    }

    /// Run every block rule's check at absolute line index `line` without
    /// consuming it.
    ///
    /// Returns `false` if `line` lies outside
    /// [`line_min`](Self::line_min)`..`[`line_max`](Self::line_max) or no rule
    /// matches. Restores [`line`](Self::line) afterward, including on unwind.
    pub fn test_rules_at(&mut self, line: usize) -> bool {
        let interrupt = self.interrupt;
        self.test_rules_at_with_interrupt(line, interrupt)
    }

    /// Whether the given line is empty.
    pub fn is_empty(&self, line: usize) -> bool {
        self.line_offsets
            .get(line)
            .is_some_and(|offsets| offsets.first_nonspace() >= offsets.line_end())
    }

    fn skip_empty_lines(&self, from: usize) -> usize {
        let mut line = from;
        while line != self.line_max && self.is_empty(line) {
            line += 1;
        }
        line
    }

    /// Return the indent of a specific line, taking blockquotes and lists into
    /// account; it may be negative if the text is less indented than the
    /// current list item.
    pub fn line_indent(&self, line: usize) -> i32 {
        self.line_offsets.get(line).map_or(0, |offsets| {
            let blk_indent = i32::try_from(self.blk_indent).unwrap_or(i32::MAX);
            offsets.indent_nonspace.saturating_sub(blk_indent)
        })
    }

    /// Return a single line, trimming initial spaces.
    pub fn get_line(&self, line: usize) -> &str {
        let Some(offsets) = self.line_offsets.get(line) else {
            return "";
        };
        &self.src[offsets.first_nonspace()..offsets.line_end()]
    }

    /// Return the starting byte offset of [`get_line`](Self::get_line)`(line)`
    /// within [`source`](Self::source), or `None` if `line` is out of bounds.
    pub fn line_byte_offset(&self, line: usize) -> Option<usize> {
        self.line_offsets
            .get(line)
            .map(|offsets| offsets.first_nonspace())
    }

    #[inline]
    fn line_content_indent(&self, line: usize, offsets: &LineOffset) -> usize {
        if let Some(indent) = offsets.inline_content_indent() {
            indent
        } else {
            self.overflow_content_indent_cold(line)
        }
    }

    #[cold]
    #[inline(never)]
    fn overflow_content_indent_cold(&self, line: usize) -> usize {
        self.overflow_content_indents
            .as_deref()
            .and_then(|entries| entries.iter().rev().find(|&&(idx, _)| idx == line))
            .map_or(0, |&(_, indent)| indent)
    }

    /// Cut the absolute line range `begin..end` (excluding `end`) from the
    /// source, stripping up to `indent` leading columns.
    ///
    /// Returns the extracted lines plus a mapping from each result line start
    /// to its source byte offset.
    ///
    /// # Panics
    ///
    /// Panics if `end` exceeds the document's line count (in particular, callers
    /// should keep `begin..end` inside [`line_min`](Self::line_min)`..=`[`line_max`](Self::line_max)).
    pub fn get_lines(
        &self,
        begin: usize,
        end: usize,
        indent: usize,
        keep_last_lf: bool,
    ) -> (String, crate::parser::inline::InlineMapping) {
        #[cfg(feature = "sourcemap")]
        let mut mapping = if begin < end && self.record_sourcemap {
            crate::parser::inline::InlineMapping::with_capacity(end - begin)
        } else {
            crate::parser::inline::InlineMapping::default()
        };
        #[cfg(not(feature = "sourcemap"))]
        let mapping = crate::parser::inline::InlineMapping;

        if begin >= end {
            return (String::new(), mapping);
        }

        let initial_cap = if begin + 1 == end {
            let offsets = &self.line_offsets[begin];
            let mut line_indent = self.line_content_indent(begin, offsets);
            let mut first = offsets.content_start();
            let line_end = offsets.line_end();
            let first_nonspace = offsets.first_nonspace();
            let tab_offset = offsets.tab_offset() as usize;
            let stripped = line_indent < indent;

            while first < line_end && line_indent < indent {
                match self.src.as_bytes()[first] {
                    b' ' => line_indent += 1,
                    b'\t' => {
                        let column = (line_indent + tab_offset) & 3;
                        line_indent += 4 - column;
                    }
                    // Consumed list markers count as whitespace.
                    _ if first < first_nonspace => line_indent += 1,
                    _ => break,
                }
                first += 1;
            }

            let pad = if stripped && line_indent > indent {
                line_indent - indent
            } else {
                0
            };
            let slice = &self.src[first..line_end];
            let mut result = String::with_capacity(pad + slice.len() + usize::from(keep_last_lf));

            #[cfg(feature = "sourcemap")]
            if self.record_sourcemap {
                mapping.push((0, first));
            }

            push_spaces(&mut result, pad);
            result.push_str(slice);
            if keep_last_lf {
                result.push('\n');
            }
            return (result, mapping);
        } else {
            self.line_offsets[end - 1]
                .line_end()
                .saturating_sub(self.line_offsets[begin].content_start())
                .saturating_add(usize::from(keep_last_lf))
        };

        let mut result = String::with_capacity(initial_cap);
        for line in begin..end {
            let offsets = &self.line_offsets[line];
            let add_last_lf = line + 1 < end || keep_last_lf;

            // Strip the indent, expanding tabs with the container's tab stops;
            // a cut inside a tab is re-added as spaces.
            let mut line_indent = self.line_content_indent(line, offsets);
            let mut first = offsets.content_start();
            let line_end = offsets.line_end();
            let first_nonspace = offsets.first_nonspace();
            let tab_offset = offsets.tab_offset() as usize;
            let stripped = line_indent < indent;

            while first < line_end && line_indent < indent {
                match self.src.as_bytes()[first] {
                    b' ' => line_indent += 1,
                    b'\t' => {
                        let column = (line_indent + tab_offset) & 3;
                        line_indent += 4 - column;
                    }
                    // Consumed list markers count as whitespace.
                    _ if first < first_nonspace => line_indent += 1,
                    _ => break,
                }
                first += 1;
            }

            #[cfg(feature = "sourcemap")]
            if self.record_sourcemap {
                mapping.push((result.len(), first));
            }

            if stripped && line_indent > indent {
                push_spaces(&mut result, line_indent - indent);
            }
            result.push_str(&self.src[first..line_end]);
            if add_last_lf {
                result.push('\n');
            }
        }
        (result, mapping)
    }

    /// Create a placeholder node for inline content parsed after the block pass.
    ///
    /// See [`InlineMapping`](crate::parser::inline::InlineMapping) for the mapping
    /// requirements. Source offsets on the resulting inline nodes are hints.
    pub fn pending_inline(
        &mut self,
        source: String,
        mapping: crate::parser::inline::InlineMapping,
    ) -> NodeId {
        self.document.create_node(PendingInline {
            content: source,
            mapping,
        })
    }

    /// Create a deferred inline node from a UTF-8 byte `range` of
    /// [`get_line`](Self::get_line)`(line)`, attaching source mapping
    /// automatically when `sourcemap` is enabled.
    ///
    /// Returns `None` if `line` is out of bounds or `range` is invalid.
    pub fn pending_inline_slice(&mut self, line: usize, range: Range<usize>) -> Option<NodeId> {
        let offsets = self.line_offsets.get(line)?;
        let slice = self.src[offsets.first_nonspace()..offsets.line_end()].get(range.clone())?;
        let content = slice.to_owned();
        #[cfg(feature = "sourcemap")]
        let mapping = if self.record_sourcemap {
            vec![(0, offsets.first_nonspace() + range.start)]
        } else {
            Vec::new()
        };
        #[cfg(not(feature = "sourcemap"))]
        let mapping = crate::parser::inline::InlineMapping;
        Some(self.pending_inline(content, mapping))
    }

    /// Whether this block state records source maps against the outer document source.
    #[cfg(feature = "sourcemap")]
    pub(crate) fn records_sourcemap(&self) -> bool {
        self.record_sourcemap
    }

    /// Return the best-effort source span covering lines `start_line..=end_line`.
    /// Returns `None` if the range is out of bounds, out of order, or inside a
    /// synthesized nested source parsed via [`Self::tokenize_nested_str`].
    #[must_use]
    #[cfg(feature = "sourcemap")]
    pub fn get_map(
        &self,
        start_line: usize,
        end_line: usize,
    ) -> Option<crate::common::sourcemap::SourcePos> {
        if !self.record_sourcemap || start_line > end_line {
            return None;
        }

        let start = self.line_offsets.get(start_line)?;
        let end = self.line_offsets.get(end_line)?;
        if start.first_nonspace() > end.line_end() {
            return None;
        }

        Some(crate::common::sourcemap::SourcePos::new(
            start.first_nonspace(),
            end.line_end(),
        ))
    }
}

#[inline]
fn push_spaces(output: &mut String, mut count: usize) {
    const SPACES: &str = "        ";
    while count > 0 {
        let chunk = count.min(SPACES.len());
        output.push_str(&SPACES[..chunk]);
        count -= chunk;
    }
}

/// Assert that a successful block rule advances from `start` and stays within
/// the current window. Also enforced in release builds, since a zero-length
/// success would loop forever.
#[inline]
fn block_progress(
    index: usize,
    start: usize,
    line: usize,
    line_max: usize,
    line_count: usize,
    len: usize,
) {
    assert!(
        len > 0
            && line
                .checked_add(len)
                .is_some_and(|end| { end > start && end <= line_max && end <= line_count }),
        "block rule {index} reported invalid run length {len} at {line} (started at {start})"
    );
}

#[cfg(test)]
mod tests;
