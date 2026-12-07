//! Registry of renderers, keyed by output format and node payload type.

use std::any::TypeId;
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;

use super::context::{RenderContext, RenderShared};
use super::protocol::{FormatRenderers, TypedNodeRenderer};
use super::{NodeRenderer, RenderOptions, Writer};
use crate::common::extset::RenderExtSet;
use crate::document::{Document, NodeId, NodeValue};

/// Upper bound for upfront HTML output pre-allocation so sparse or edited
/// documents with large retained sources never reserve multi-megabyte buffers
/// before producing output.
const MAX_HTML_PREALLOC_BYTES: usize = 512 * 1024;

/// Minimum pre-allocated capacity that triggers a cold shrink when the rendered
/// HTML ends up much shorter than estimated.
const SHRINK_PREALLOC_MIN_CAP: usize = 4 * 1024;

/// Registry keyed by output format and concrete node payload type.
///
/// Adding the same pair again replaces the previous renderer and returns
/// `true`. This gives applications an explicit override mechanism.
#[derive(Default, Clone)]
pub struct RendererRegistry {
    formats: HashMap<String, FormatRenderers>,
}

impl fmt::Debug for RendererRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RendererRegistry")
            .field("formats", &self.formats.len())
            .field(
                "renderers",
                &self.formats.values().map(HashMap::len).sum::<usize>(),
            )
            .finish()
    }
}

impl RendererRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register or replace the renderer for `T` in `format`.
    pub fn add<T, R>(&mut self, format: impl Into<String>, renderer: R) -> bool
    where
        T: NodeValue,
        R: NodeRenderer<T>,
    {
        self.formats
            .entry(format.into())
            .or_default()
            .insert(
                TypeId::of::<T>(),
                std::sync::Arc::new(TypedNodeRenderer::<T, R> {
                    renderer,
                    marker: PhantomData,
                }),
            )
            .is_some()
    }

    pub fn contains<T: NodeValue>(&self, format: &str) -> bool {
        self.formats
            .get(format)
            .is_some_and(|renderers| renderers.contains_key(&TypeId::of::<T>()))
    }

    pub fn remove<T: NodeValue>(&mut self, format: &str) -> bool {
        let Some(renderers) = self.formats.get_mut(format) else {
            return false;
        };
        let removed = renderers.remove(&TypeId::of::<T>()).is_some();
        if renderers.is_empty() {
            self.formats.remove(format);
        }
        removed
    }

    /// Render a document.
    ///
    /// When a node has no renderer registered for `format`:
    /// - if the node has children (or is an internal transparent wrapper),
    ///   rendering transparently descends into its children;
    /// - otherwise (a non-transparent leaf or empty container), rendering
    ///   panics.
    ///
    /// In particular, requesting an unregistered format panics as soon as a
    /// non-transparent leaf or empty container is reached; an empty document
    /// with only transparent nodes returns an empty string.
    ///
    /// # Panics
    ///
    /// Panics if a non-transparent node with no children has no renderer
    /// registered for `format`.
    pub fn render(&self, document: &Document, format: &str, options: &RenderOptions) -> String {
        self.render_subtree(document, document.root(), format, options)
    }

    /// Render a subtree using the same format registry.
    ///
    /// Follows the same missing-renderer behavior as [`RendererRegistry::render`].
    ///
    /// # Panics
    ///
    /// Panics if `root` is not a valid [`NodeId`] in `document`, or if a
    /// non-transparent node with no children has no renderer registered for
    /// `format`.
    pub fn render_subtree(
        &self,
        document: &Document,
        root: NodeId,
        format: &str,
        options: &RenderOptions,
    ) -> String {
        let mut ext = RenderExtSet::new();
        let initial_cap = if format == "html" && root == document.root() && document.len() > 2 {
            document
                .source()
                .len()
                .saturating_add(document.len().saturating_mul(5))
                .min(MAX_HTML_PREALLOC_BYTES)
        } else {
            0
        };
        let mut output = Writer::with_capacity(initial_cap);
        let shared = RenderShared::new(document, self.formats.get(format), format, options);
        RenderContext::new(&shared, &mut ext).render_node_inner(root, &mut output);
        let mut rendered = output.finish();
        if initial_cap >= SHRINK_PREALLOC_MIN_CAP
            && rendered.len().saturating_mul(4) < rendered.capacity()
        {
            shrink_oversized_output(&mut rendered);
        }
        rendered
    }
}

#[cold]
#[inline(never)]
fn shrink_oversized_output(output: &mut String) {
    output.shrink_to_fit();
}
