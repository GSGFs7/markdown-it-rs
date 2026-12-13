//! Recursive render engine: shared state, [`RenderContext`], and tree traversal.

use super::protocol::{FormatRenderers, TextRendererFastPath};
use super::{RenderOptions, Writer};
use crate::common::extset::RenderExtSet;
use crate::document::{Document, NodeId};

const STACK_RED_ZONE: usize = 64 * 1024;
const STACK_GROW_SIZE: usize = 1024 * 1024;

pub(super) struct RenderShared<'a> {
    document: &'a Document,
    renderers: Option<&'a FormatRenderers>,
    format: &'a str,
    options: &'a RenderOptions,
}

impl<'a> RenderShared<'a> {
    pub(super) fn new(
        document: &'a Document,
        renderers: Option<&'a FormatRenderers>,
        format: &'a str,
        options: &'a RenderOptions,
    ) -> Self {
        Self {
            document,
            renderers,
            format,
            options,
        }
    }
}

/// Recursive services shared by node renderers for one render operation.
pub struct RenderContext<'a> {
    shared: &'a RenderShared<'a>,
    ext: &'a mut RenderExtSet,
}

impl<'a> RenderContext<'a> {
    pub(super) fn new(shared: &'a RenderShared<'a>, ext: &'a mut RenderExtSet) -> Self {
        Self { shared, ext }
    }

    /// The document being rendered.
    pub fn document(&self) -> &'a Document {
        self.shared.document
    }

    /// The active output format, e.g. `"html"`.
    pub fn format(&self) -> &str {
        self.shared.format
    }

    /// Render options for the active format.
    pub fn options(&self) -> &RenderOptions {
        self.shared.options
    }

    /// Extension set for renderer-specific state.
    pub fn ext(&mut self) -> &mut RenderExtSet {
        self.ext
    }

    /// Write one line ending unless the output is already at the start of a line.
    pub fn cr(&mut self, output: &mut Writer) {
        output.cr();
    }

    /// Render one node's shell using its registered renderer, transparently
    /// descending through unknown containers.
    ///
    /// # Panics
    ///
    /// Panics if `node` is not a valid [`NodeId`] in this document, if a
    /// non-transparent leaf has no renderer for the active format, or if a
    /// renderer or formatting implementation panics.
    pub fn render_node(&mut self, node: NodeId, output: &mut Writer) {
        self.render_node_inner(node, output);
    }

    /// Render all direct children of `node` in order.
    ///
    /// # Panics
    ///
    /// Panics if `node` is not a valid [`NodeId`] in this document, if a
    /// non-transparent leaf descendant has no renderer for the active format, or
    /// if a renderer or formatting implementation panics.
    pub fn render_children(&mut self, node: NodeId, output: &mut Writer) {
        for &child in self.shared.document.children(node) {
            self.render_node_inner(child, output);
        }
    }

    // Kept non-`pub`: intra-crate calls stay direct.
    pub(super) fn render_node_inner(&mut self, id: NodeId, output: &mut Writer) {
        let node = self.shared.document.node(id);
        if let Some(text) = node.as_text()
            && let Some(renderers) = self.shared.renderers
            && matches!(
                renderers.text_fast_path(),
                TextRendererFastPath::BuiltinHtml
            )
        {
            // Non-recursive leaf: safe past the registry lookup and stack check.
            super::HtmlTextRenderer::render_text(text, output);
            return;
        }

        // Avoid `stacker::maybe_grow`: passing the render body as a closure lets
        // LLVM outline the closure and inline `stacker::grow` into hot callers.
        // Do not hoist the `Custom` text fast path above this check: custom
        // renderers own arbitrary stack frames.
        if !stacker::remaining_stack().is_some_and(|bytes| bytes >= STACK_RED_ZONE) {
            return self.render_node_on_new_stack(id, node, output);
        }
        self.render_node_body(id, node, output);
    }

    #[cold]
    #[inline(never)]
    fn render_node_on_new_stack(
        &mut self,
        id: NodeId,
        node: &'a crate::document::Node,
        output: &mut Writer,
    ) {
        stacker::grow(STACK_GROW_SIZE, || self.render_node_body(id, node, output));
    }

    #[inline(always)]
    fn render_node_body(
        &mut self,
        id: NodeId,
        node: &'a crate::document::Node,
        output: &mut Writer,
    ) {
        if let Some(renderers) = self.shared.renderers
            && node.as_text().is_some()
            && let TextRendererFastPath::Custom(renderer) = renderers.text_fast_path()
        {
            renderer.render(node, self, output);
            return;
        }

        let Some(renderer) = self
            .shared
            .renderers
            .and_then(|renderers| renderers.get(&node.type_id()))
        else {
            // Missing renderers are errors for real leaves, but internal
            // transparent wrappers may be empty and still render as nothing.
            assert!(
                node.is_transparent() || !node.children().is_empty(),
                "no {:?} renderer registered for leaf {} at {:?}",
                self.shared.format,
                node.name(),
                id,
            );

            for &child in node.children() {
                self.render_node_inner(child, output);
            }
            return;
        };

        renderer.render(node, self, output);
    }
}
