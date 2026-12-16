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
    BlockContainerLayout,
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
use crate::plugin::renderer::{ContainerHtmlRenderer, ContainerTextRenderer, Renderers};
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
    Box<dyn Fn(&mut BlockContainerState<'_>) -> Option<T> + Send + Sync + 'static>;

/// Builds one block container inside a [`PluginSpec`].
///
/// A parser and at least one renderer are required before calling
/// [`finish`](Self::finish) (otherwise `finish` panics).
/// Paragraph interruption is disabled by default.
#[must_use = "call finish() to add this container to its plugin"]
pub struct BlockContainerBuilder<T: NodeValue> {
    plugin: PluginSpec,
    rule: Option<String>,
    interrupts_paragraph: bool,
    parse: Option<ContainerParseFn<T>>,
    renderers: Renderers,
}

impl<T: NodeValue> BlockContainerBuilder<T> {
    pub(in crate::plugin) fn new(plugin: PluginSpec) -> Self {
        Self {
            plugin,
            rule: None,
            interrupts_paragraph: false,
            parse: None,
            renderers: Renderers::default(),
        }
    }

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
    /// Read lines with [`BlockContainerState::line`], inspect indentation with
    /// [`BlockContainerState::line_indent`], and record the container's line
    /// layout on [`BlockContainerState`] (for example via
    /// [`BlockContainerState::closed_at`] or [`BlockContainerState::body_until`]).
    /// Returning `None` rolls back any layout changes; returning `Some` creates
    /// the node and parses its body as nested block markup.
    ///
    /// The callback must be free of side effects because it may also run while
    /// probing paragraph interruption.
    pub fn parse<F>(mut self, parse: F) -> Self
    where
        F: Fn(&mut BlockContainerState<'_>) -> Option<T> + Send + Sync + 'static,
    {
        self.parse = Some(Box::new(parse));
        self
    }

    /// Register a block HTML callback (use [`ContainerHtml::render_children`]
    /// for the body; separated from adjacent blocks by line breaks).
    pub fn render_html<F>(self, render: F) -> Self
    where
        F: Fn(&T, &mut ContainerHtml<'_, '_>) + Send + Sync + 'static,
    {
        self.render_with("html", ContainerHtmlRenderer::<F, T, true>::new(render))
    }

    /// Register a block plain-text callback (use [`ContainerText::render_children`]
    /// for the body; separated from adjacent blocks by line breaks).
    pub fn render_text<F>(self, render: F) -> Self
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
    pub fn html_tag(self, tag: impl Into<String>) -> Self {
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
    ) -> Self {
        self.renderers.add::<T, _>(format, renderer);
        self
    }

    /// Allow finishing without registering any [`NodeRenderer`]s.
    ///
    /// Use this for AST-only nodes consumed directly from
    /// [`Document`](crate::document::Document) (for example, in native UI
    /// renderers) that do not target text or HTML output formats.
    pub fn ast_only(mut self) -> Self {
        self.renderers.mark_ast_only();
        self
    }

    /// Add the container to its plugin and continue building that plugin.
    ///
    /// # Panics
    ///
    /// Panics if no parser was configured, or if neither a renderer nor
    /// [`ast_only`](Self::ast_only) was configured.
    #[track_caller]
    pub fn finish(self) -> PluginSpec {
        let Some(parse) = self.parse else {
            self.plugin
                .missing_setting(self.rule.as_deref(), "block_container", "parse()");
        };
        let installer = ConfiguredBlockContainer::<T> {
            rule: self.rule,
            interrupts_paragraph: self.interrupts_paragraph,
            parse,
        };
        self.renderers
            .attach(self.plugin, "block_container", installer)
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

    fn parse(&self, state: &BlockState<'_>) -> Option<(T, BlockContainerLayout, usize)> {
        // Like built-in block rules, an indented code line cannot start a
        // construct.
        if state.line_indent(state.line) >= state.md.max_indent {
            return None;
        }

        let window_end = block_window_end(state);
        let mut cx = BlockContainerState::new(
            state.src,
            &state.line_offsets,
            state.line,
            window_end,
            state.blk_indent,
            state.md,
        );
        let value = (self.parse)(&mut cx)?;
        let layout = cx.layout();
        let total = self.validate(state, window_end, layout);
        Some((value, layout, total))
    }

    fn validate(
        &self,
        state: &BlockState<'_>,
        window_end: usize,
        layout: BlockContainerLayout,
    ) -> usize {
        assert_rule!(
            state,
            layout.open_lines > 0,
            "block container rule {:?} must consume at least one opening line",
            self.rule_label()
        );
        let total = layout
            .open_lines
            .checked_add(layout.body_lines)
            .and_then(|total| total.checked_add(layout.close_lines));
        #[cfg(debug_assertions)]
        let total = total.unwrap_or_else(|| {
            panic!(
                "block container rule {:?} line counts overflowed\n  {}",
                self.rule_label(),
                state.diagnostic_context()
            )
        });
        #[cfg(not(debug_assertions))]
        let total = total.expect("block container line counts overflowed");
        assert_rule!(
            state,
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
        let (value, layout, total) = self.parse(state)?;
        let BlockContainerLayout {
            open_lines,
            body_lines,
            content_indent,
            ..
        } = layout;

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
