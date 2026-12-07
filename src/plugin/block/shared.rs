//! Shared cursors, registration, and dispatch for block plugins.
//!
//! One static [`BlockRule`] adapter dispatches to all configured block leaves
//! and containers. Callbacks live in [`MarkdownIt::ext`], so the parser core
//! needs no dynamic block-rule representation.

use std::fmt;
use std::sync::Arc;

use crate::MarkdownIt;
use crate::document::NodeId;
use crate::parser::block::{BlockRule, BlockState, LineOffset};

/// Mutable cursor passed to block leaf parsers.
///
/// A leaf commits consumption only when its callback returns `Some`, so a
/// failed match rolls back automatically. Line offsets are relative to the
/// current cursor, starting at the rule's first line. Block containers use
/// [`BlockContainerState`] instead.
#[derive(Debug)]
pub struct BlockPluginState<'a> {
    source: &'a str,
    line_offsets: &'a [LineOffset],
    start: usize,
    line_max: usize,
    blk_indent: usize,
    consumed: usize,
    markdown_it: &'a MarkdownIt,
}

impl<'a> BlockPluginState<'a> {
    pub(super) fn new(
        source: &'a str,
        line_offsets: &'a [LineOffset],
        start: usize,
        line_max: usize,
        blk_indent: usize,
        markdown_it: &'a MarkdownIt,
    ) -> Self {
        Self {
            source,
            line_offsets,
            start,
            line_max,
            blk_indent,
            consumed: 0,
            markdown_it,
        }
    }

    fn index(&self, offset: usize) -> Option<usize> {
        let index = self.start.checked_add(self.consumed)?.checked_add(offset)?;
        (index < self.line_max).then_some(index)
    }

    /// Return a line by offset, or `None` past the block window.
    ///
    /// Leading indentation and the line ending are stripped.
    pub fn line(&self, offset: usize) -> Option<&'a str> {
        let index = self.index(offset)?;
        let offsets = self.line_offsets.get(index)?;
        Some(&self.source[offsets.first_nonspace()..offsets.line_end()])
    }

    /// Return a line's indentation relative to the active block container.
    ///
    /// Returns `None` past the block window. The value can be negative when a
    /// line outdents the current list item.
    pub fn line_indent(&self, offset: usize) -> Option<i32> {
        let index = self.index(offset)?;
        let offsets = self.line_offsets.get(index)?;
        Some(offsets.indent_nonspace - self.blk_indent as i32)
    }

    /// Return whether a line is empty, or `None` past the block window.
    pub fn is_empty(&self, offset: usize) -> Option<bool> {
        let index = self.index(offset)?;
        Some(self.line_offsets[index].first_nonspace() >= self.line_offsets[index].line_end())
    }

    /// The complete Markdown source visible to the block parser.
    pub fn source(&self) -> &'a str {
        self.source
    }

    /// Parser instance that owns the active block rule.
    pub fn markdown_it(&self) -> &'a MarkdownIt {
        self.markdown_it
    }

    /// Number of lines consumed so far.
    pub fn consumed_lines(&self) -> usize {
        self.consumed
    }

    /// Number of unconsumed lines remaining in the current block window.
    pub fn remaining_lines(&self) -> usize {
        self.line_max
            .saturating_sub(self.start)
            .saturating_sub(self.consumed)
    }

    /// Consume `lines` lines.
    ///
    /// Returns `false` without moving the cursor if they fall outside the
    /// current block window.
    pub fn advance_lines(&mut self, lines: usize) -> bool {
        let Some(consumed) = self.consumed.checked_add(lines) else {
            return false;
        };
        if self
            .start
            .checked_add(consumed)
            .is_none_or(|end| end > self.line_max)
        {
            return false;
        }
        self.consumed = consumed;
        true
    }
}

/// Layout recorded on [`BlockContainerState`] during parsing.
#[derive(Debug, Clone, Copy)]
pub(super) struct BlockContainerLayout {
    pub(super) open_lines: usize,
    pub(super) body_lines: usize,
    pub(super) close_lines: usize,
    pub(super) content_indent: usize,
}

/// Line view and layout state passed to block container parsers.
///
/// Offsets are relative to the container's first line. Configure the container
/// layout with [`open_lines`](Self::open_lines), [`body_lines`](Self::body_lines),
/// [`body_until`](Self::body_until), [`closed_at`](Self::closed_at),
/// [`close_lines`](Self::close_lines), and [`content_indent`](Self::content_indent).
/// By default `open_lines = 1` and `body_lines = close_lines = content_indent = 0`.
/// Consumption is committed only when the callback returns `Some`, so a failed
/// match rolls back automatically.
#[derive(Debug)]
pub struct BlockContainerState<'a> {
    source: &'a str,
    line_offsets: &'a [LineOffset],
    start: usize,
    line_max: usize,
    blk_indent: usize,
    markdown_it: &'a MarkdownIt,
    layout: BlockContainerLayout,
}

impl<'a> BlockContainerState<'a> {
    pub(super) fn new(
        source: &'a str,
        line_offsets: &'a [LineOffset],
        start: usize,
        line_max: usize,
        blk_indent: usize,
        markdown_it: &'a MarkdownIt,
    ) -> Self {
        Self {
            source,
            line_offsets,
            start,
            line_max,
            blk_indent,
            markdown_it,
            layout: BlockContainerLayout {
                open_lines: 1,
                body_lines: 0,
                close_lines: 0,
                content_indent: 0,
            },
        }
    }

    pub(super) fn layout(&self) -> BlockContainerLayout {
        self.layout
    }

    fn index(&self, offset: usize) -> Option<usize> {
        let index = self.start.checked_add(offset)?;
        (index < self.line_max).then_some(index)
    }

    /// Line at `offset` (trimmed of leading indent and line ending), or `None` past the window.
    pub fn line(&self, offset: usize) -> Option<&'a str> {
        let index = self.index(offset)?;
        let offsets = self.line_offsets.get(index)?;
        Some(&self.source[offsets.first_nonspace()..offsets.line_end()])
    }

    /// Line indentation relative to the active container (may be negative), or `None` past the window.
    pub fn line_indent(&self, offset: usize) -> Option<i32> {
        let index = self.index(offset)?;
        let offsets = self.line_offsets.get(index)?;
        Some(offsets.indent_nonspace - self.blk_indent as i32)
    }

    /// Whether the line at `offset` is empty, or `None` past the window.
    pub fn is_empty(&self, offset: usize) -> Option<bool> {
        let index = self.index(offset)?;
        Some(self.line_offsets[index].first_nonspace() >= self.line_offsets[index].line_end())
    }

    /// Complete Markdown source visible to the block parser.
    pub fn source(&self) -> &'a str {
        self.source
    }

    /// Parser instance that owns the active block rule.
    pub fn markdown_it(&self) -> &'a MarkdownIt {
        self.markdown_it
    }

    /// Number of lines visible from the container's first line.
    pub fn remaining_lines(&self) -> usize {
        self.line_max.saturating_sub(self.start)
    }

    /// Set the number of opening lines (default `1`, must be `>= 1`).
    pub fn open_lines(&mut self, lines: usize) -> &mut Self {
        self.layout.open_lines = lines;
        self
    }

    /// Set the number of body lines parsed as nested block markup (default `0`).
    pub fn body_lines(&mut self, lines: usize) -> &mut Self {
        self.layout.body_lines = lines;
        self
    }

    /// Set `body_lines` to `close_line - open_lines` (call after [`open_lines`](Self::open_lines)).
    ///
    /// # Panics
    ///
    /// Panics if `close_line < open_lines`.
    pub fn body_until(&mut self, close_line: usize) -> &mut Self {
        assert!(
            close_line >= self.layout.open_lines,
            "block container body cannot end before its opening lines"
        );
        self.layout.body_lines = close_line - self.layout.open_lines;
        self
    }

    /// Shorthand for `self.body_until(close_line).close_lines(1)`.
    ///
    /// # Panics
    ///
    /// Panics if `close_line < open_lines`.
    pub fn closed_at(&mut self, close_line: usize) -> &mut Self {
        self.body_until(close_line).close_lines(1)
    }

    /// Set the number of closing lines to skip (default `0`).
    pub fn close_lines(&mut self, lines: usize) -> &mut Self {
        self.layout.close_lines = lines;
        self
    }

    /// Set the additional indentation reserved for the body (default `0`).
    pub fn content_indent(&mut self, indent: usize) -> &mut Self {
        self.layout.content_indent = indent;
        self
    }
}

/// Type-erased block plugin rule stored in the parser extension set.
pub(in crate::plugin) trait ErasedBlockPlugin: fmt::Debug + Send + Sync {
    fn check(&self, state: &BlockState<'_>) -> Option<()>;
    fn run(&self, state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)>;
}

/// All configured block plugins share one static [`BlockRule`] adapter, keeping
/// the parser core unaware of dynamic block rules.
#[derive(Debug, Default)]
struct BlockPluginRegistry {
    plugins: Vec<Arc<dyn ErasedBlockPlugin>>,
}

#[derive(Debug)]
struct BlockPluginRule;

impl BlockRule for BlockPluginRule {
    const NAMES: &'static [&'static str] = &["plugin_block"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        let registry = state.md.ext.get::<BlockPluginRegistry>()?;
        registry
            .plugins
            .iter()
            .find_map(|plugin| plugin.check(state))
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let registry = state.md.ext.get::<BlockPluginRegistry>()?;
        registry.plugins.iter().find_map(|plugin| plugin.run(state))
    }
}

pub(in crate::plugin) fn install_block_plugin(
    md: &mut MarkdownIt,
    plugin: Arc<dyn ErasedBlockPlugin>,
) {
    md.ext
        .get_or_insert_default::<BlockPluginRegistry>()
        .plugins
        .push(plugin);

    if !md.block.has_rule::<BlockPluginRule>() {
        md.block
            .add_rule::<BlockPluginRule>()
            .before_named("paragraph");
    }
}

pub(in crate::plugin) fn block_window_end(state: &BlockState<'_>) -> usize {
    // End the window before the first non-empty line that outdents past the
    // current container (relevant inside list items).
    let mut window_end = state.line + 1;
    while window_end < state.line_max {
        if !state.is_empty(window_end) && state.line_indent(window_end) < 0 {
            break;
        }
        window_end += 1;
    }
    window_end
}
