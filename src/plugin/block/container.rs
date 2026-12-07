//! High-level block containers.
//!
//! A container parses a fixed opening region, parses its body as nested block
//! markup, and attaches the resulting nodes to a payload node. Use
//! [`PluginSpec::block_container`](crate::plugin::PluginSpec::block_container)
//! to build one.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use super::shared::{
    BlockContainerState,
    ErasedBlockPlugin,
    block_window_end,
    install_block_plugin,
};
use crate::MarkdownIt;
use crate::document::{Node, NodeId, NodeValue};
use crate::parser::block::BlockState;
use crate::plugin::PluginSpec;
use crate::plugin::container_context::{ContainerHtml, ContainerText};
use crate::plugin::html::validate_tag;
use crate::plugin::renderer::{
    ContainerHtmlRenderer,
    ContainerTextRenderer,
    Renderers,
    WithRenderer,
};
use crate::plugin::spec::{PluginInstallContext, PluginInstaller};
use crate::render::{NodeRenderer, RenderContext, Writer, write_html_close, write_html_open};

pub(super) struct BlockContainerTagRenderer<T> {
    tag: String,
    payload: PhantomData<fn() -> T>,
}

impl<T> BlockContainerTagRenderer<T> {
    fn new(tag: String) -> Self {
        Self {
            tag,
            payload: PhantomData,
        }
    }
}

impl<T: NodeValue> NodeRenderer<T> for BlockContainerTagRenderer<T> {
    fn render(&self, node: &Node, _: &T, context: &mut RenderContext<'_>, output: &mut Writer) {
        context.cr(output);
        write_html_open(output, &self.tag, node.attrs());
        if !node.children().is_empty() {
            context.cr(output);
            context.render_children(node.id(), output);
        }
        write_html_close(output, &self.tag);
        context.cr(output);
    }
}

type ContainerParseFn<T> =
    Arc<dyn Fn(&BlockContainerState<'_>) -> Option<BlockContainerParse<T>> + Send + Sync + 'static>;

/// Layout returned by a block container parser (line counts relative to the opening line).
///
/// `open_lines` must be `>= 1`. The builder parses `body_lines` as nested blocks
/// and skips `close_lines` (`0` for an unclosed container). Use
/// [`closed_at`](Self::closed_at) for a one-line closing marker, or
/// [`body_until`](Self::body_until) with [`close_lines`](Self::close_lines) for
/// multi-line closings.
#[derive(Debug)]
pub struct BlockContainerParse<T> {
    /// Payload stored on the container node.
    pub value: T,
    /// Lines forming the opening fence or header. Must be greater than zero.
    pub open_lines: usize,
    /// Lines between the opening and closing markers, parsed as markup.
    pub body_lines: usize,
    /// Lines forming the closing marker.
    pub close_lines: usize,
    /// Additional indentation reserved for the body (added to the active block
    /// indent while parsing nested blocks).
    pub content_indent: usize,
}

impl<T> BlockContainerParse<T> {
    /// Create a layout with `open_lines = 1` and `body_lines = close_lines = content_indent = 0`.
    pub fn new(value: T) -> Self {
        Self {
            value,
            open_lines: 1,
            body_lines: 0,
            close_lines: 0,
            content_indent: 0,
        }
    }

    /// Set the number of opening lines (default `1`, must be `>= 1`).
    #[must_use]
    pub fn open_lines(mut self, lines: usize) -> Self {
        self.open_lines = lines;
        self
    }

    /// Set the number of body lines.
    #[must_use]
    pub fn body_lines(mut self, lines: usize) -> Self {
        self.body_lines = lines;
        self
    }

    /// Set `body_lines` to `close_line - open_lines` (call after [`open_lines`](Self::open_lines)).
    ///
    /// # Panics
    ///
    /// Panics if `close_line < self.open_lines`.
    #[must_use]
    pub fn body_until(mut self, close_line: usize) -> Self {
        assert!(
            close_line >= self.open_lines,
            "block container body cannot end before its opening lines"
        );
        self.body_lines = close_line - self.open_lines;
        self
    }

    /// Shorthand for `self.body_until(close_line).close_lines(1)`.
    ///
    /// # Panics
    ///
    /// Panics if `close_line < self.open_lines`.
    #[must_use]
    pub fn closed_at(self, close_line: usize) -> Self {
        self.body_until(close_line).close_lines(1)
    }

    /// Set the number of closing lines to skip (default `0`).
    #[must_use]
    pub fn close_lines(mut self, lines: usize) -> Self {
        self.close_lines = lines;
        self
    }

    /// Set the additional indentation reserved for the body (default `0`).
    #[must_use]
    pub fn content_indent(mut self, indent: usize) -> Self {
        self.content_indent = indent;
        self
    }
}

/// Builds one block container inside a [`PluginSpec`].
///
/// A parser and at least one renderer are required before [`finish`](Self::finish).
/// Paragraph interruption is disabled by default.
#[must_use = "call finish() to add this container to its plugin"]
pub struct BlockContainerBuilder<T: NodeValue, P = (), R = ()> {
    plugin: PluginSpec,
    rule: Option<String>,
    interrupts_paragraph: bool,
    parse: P,
    render: R,
    renderers: Renderers,
    payload: PhantomData<fn() -> T>,
}

impl<T: NodeValue> BlockContainerBuilder<T> {
    pub(in crate::plugin) fn new(plugin: PluginSpec) -> Self {
        Self {
            plugin,
            rule: None,
            interrupts_paragraph: false,
            parse: (),
            render: (),
            renderers: Renderers::default(),
            payload: PhantomData,
        }
    }
}

impl<T: NodeValue, P, R> BlockContainerBuilder<T, P, R> {
    /// Set an optional local name for this rule (used in diagnostics and
    /// duplicate-rule checks within the owning plugin).
    pub fn name(mut self, rule: impl Into<String>) -> Self {
        self.rule = Some(rule.into());
        self
    }

    /// Allow this container to interrupt an open paragraph (default `false`).
    pub fn interrupts_paragraph(mut self, interrupts: bool) -> Self {
        self.interrupts_paragraph = interrupts;
        self
    }

    /// Set the parser for the container layout.
    ///
    /// Read lines with [`BlockContainerState::line`] and inspect indentation
    /// with [`BlockContainerState::line_indent`]. Return the payload and line
    /// counts; the builder creates the node and parses the body after a
    /// successful match. The counts are always relative to the callback's
    /// initial line and are the only source of consumption.
    ///
    /// The callback must be free of side effects because it may also run while
    /// probing paragraph interruption.
    pub fn parse<F>(self, parse: F) -> BlockContainerBuilder<T, F, R>
    where
        F: Fn(&BlockContainerState<'_>) -> Option<BlockContainerParse<T>> + Send + Sync + 'static,
    {
        BlockContainerBuilder {
            plugin: self.plugin,
            rule: self.rule,
            interrupts_paragraph: self.interrupts_paragraph,
            parse,
            render: self.render,
            renderers: self.renderers,
            payload: PhantomData,
        }
    }

    /// Register a block HTML callback (use [`ContainerHtml::render_children`]
    /// for the body; separated from adjacent blocks by line breaks).
    pub fn render_html<F>(self, render: F) -> BlockContainerBuilder<T, P, WithRenderer>
    where
        F: Fn(&T, &mut ContainerHtml<'_, '_>) + Send + Sync + 'static,
    {
        self.render_with("html", ContainerHtmlRenderer::<F, T, true>::new(render))
    }

    /// Register a block plain-text callback (use [`ContainerText::render_children`]
    /// for the body; separated from adjacent blocks by line breaks).
    pub fn render_text<F>(self, render: F) -> BlockContainerBuilder<T, P, WithRenderer>
    where
        F: Fn(&T, &mut ContainerText<'_, '_>) + Send + Sync + 'static,
    {
        self.render_with("text", ContainerTextRenderer::<F, T, true>::new(render))
    }

    /// Wrap this container's children in HTML `tag`, preserving node attributes.
    ///
    /// # Panics
    ///
    /// Panics if `tag` is not a valid ASCII HTML tag name.
    pub fn html_tag(self, tag: impl Into<String>) -> BlockContainerBuilder<T, P, WithRenderer> {
        let tag = tag.into();
        validate_tag(&tag);
        self.render_with("html", BlockContainerTagRenderer::<T>::new(tag))
    }

    /// Register a low-level [`NodeRenderer`] for `format`.
    ///
    /// The renderer controls its own block line breaks and can emit children
    /// via [`RenderContext::render_children`].
    pub fn render_with<N: NodeRenderer<T>>(
        mut self,
        format: impl Into<String>,
        renderer: N,
    ) -> BlockContainerBuilder<T, P, WithRenderer> {
        self.renderers.add::<T, _>(format, renderer);
        BlockContainerBuilder {
            plugin: self.plugin,
            rule: self.rule,
            interrupts_paragraph: self.interrupts_paragraph,
            parse: self.parse,
            render: WithRenderer,
            renderers: self.renderers,
            payload: PhantomData,
        }
    }
}

impl<T: NodeValue, P> BlockContainerBuilder<T, P, WithRenderer>
where
    P: Fn(&BlockContainerState<'_>) -> Option<BlockContainerParse<T>> + Send + Sync + 'static,
{
    /// Add the container to its plugin and continue building that plugin.
    pub fn finish(self) -> PluginSpec {
        let installer = ConfiguredBlockContainer::<T> {
            rule: self.rule,
            interrupts_paragraph: self.interrupts_paragraph,
            parse: Arc::new(self.parse),
        };
        self.plugin.with_installer(self.renderers.attach(installer))
    }
}

struct ConfiguredBlockContainer<T: NodeValue> {
    rule: Option<String>,
    interrupts_paragraph: bool,
    parse: ContainerParseFn<T>,
}

impl<T: NodeValue> fmt::Debug for ConfiguredBlockContainer<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfiguredBlockContainer")
            .field("rule", &self.rule)
            .field("interrupts_paragraph", &self.interrupts_paragraph)
            .finish_non_exhaustive()
    }
}

impl<T: NodeValue> ConfiguredBlockContainer<T> {
    fn rule_label(&self) -> &str {
        self.rule.as_deref().unwrap_or("<unnamed>")
    }

    fn parse(&self, state: &BlockState<'_>) -> Option<(BlockContainerParse<T>, usize)> {
        // Like built-in block rules, an indented code line cannot start a
        // construct.
        if state.line_indent(state.line) >= state.md.max_indent {
            return None;
        }

        let window_end = block_window_end(state);
        let cx = BlockContainerState::new(
            state.src,
            &state.line_offsets,
            state.line,
            window_end,
            state.blk_indent,
            state.md,
        );
        let parsed = (self.parse)(&cx)?;
        let total = self.validate(state, window_end, &parsed);
        Some((parsed, total))
    }

    fn validate(
        &self,
        state: &BlockState<'_>,
        window_end: usize,
        parsed: &BlockContainerParse<T>,
    ) -> usize {
        assert!(
            parsed.open_lines > 0,
            "block container rule {:?} must consume at least one opening line",
            self.rule_label()
        );
        let total = parsed
            .open_lines
            .checked_add(parsed.body_lines)
            .and_then(|total| total.checked_add(parsed.close_lines))
            .expect("block container line counts overflowed");
        assert!(
            state
                .line
                .checked_add(total)
                .is_some_and(|end| end <= window_end),
            "block container rule {:?} consumed past the source window",
            self.rule_label()
        );
        total
    }

    fn check(&self, state: &BlockState<'_>) -> Option<()> {
        if !self.interrupts_paragraph {
            return None;
        }
        self.parse(state).map(|_| ())
    }

    fn run(&self, state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let (parsed, total) = self.parse(state)?;
        let BlockContainerParse {
            value,
            open_lines,
            body_lines,
            content_indent,
            ..
        } = parsed;

        let start = state.line;
        let body_start = start
            .checked_add(open_lines)
            .expect("block container body start overflowed");
        let body_end = body_start
            .checked_add(body_lines)
            .expect("block container body end overflowed");
        let node = state.document.create_node(value);
        let old_blk_indent = state.blk_indent;
        // Never let the declared indent outdent a non-empty body line: nested
        // tokenization would stop there while the container still consumed the
        // line. Reducing the effective indent keeps every body line parseable.
        let available_indent = (0..body_lines)
            .filter(|&offset| !state.is_empty(body_start + offset))
            .map(|offset| {
                let offsets = &state.line_offsets[body_start + offset];
                (offsets.indent_nonspace - old_blk_indent as i32).max(0) as usize
            })
            .min()
            .unwrap_or(content_indent);
        let content_indent = content_indent.min(available_indent);
        let body_indent = old_blk_indent
            .checked_add(content_indent)
            .expect("block container content indent overflowed");

        if body_lines > 0 {
            let _ =
                state.tokenize_nested_range_with_indent(node, body_start..body_end, body_indent);
        }
        Some((Some(node), total))
    }
}

impl<T: NodeValue> ErasedBlockPlugin for ConfiguredBlockContainer<T> {
    fn check(&self, state: &BlockState<'_>) -> Option<()> {
        ConfiguredBlockContainer::check(self, state)
    }

    fn run(&self, state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        ConfiguredBlockContainer::run(self, state)
    }
}

impl<T: NodeValue> PluginInstaller for ConfiguredBlockContainer<T> {
    fn name(&self) -> Option<&str> {
        self.rule.as_deref()
    }

    fn validate(&self) {
        if let Some(rule) = &self.rule {
            assert!(
                !rule.is_empty(),
                "dynamic block rule name must not be empty"
            );
        }
    }

    fn install(mut self: Box<Self>, md: &mut MarkdownIt, context: &PluginInstallContext<'_>) {
        self.rule = Some(context.rule_label(self.rule.as_deref()));
        install_block_plugin(md, Arc::new(*self));
    }
}
