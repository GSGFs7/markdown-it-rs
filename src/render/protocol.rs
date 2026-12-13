//! Renderer protocol: the public [`NodeRenderer`] trait and its type-erased form.

use std::any::TypeId;
use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use std::marker::PhantomData;

use super::{RenderContext, Writer};
use crate::common::typekey::TypeIdHasher;
use crate::document::{Node, NodeValue};

/// Renderer for one payload type in one output format.
///
/// ```
/// use markdown_it::document::{Document, Node};
/// use markdown_it::render::{NodeRenderer, RenderContext, Writer};
/// use markdown_it::MarkdownIt;
///
/// #[derive(Debug)]
/// struct Badge(&'static str);
///
/// struct BadgeRenderer;
/// impl NodeRenderer<Badge> for BadgeRenderer {
///     fn render(
///         &self,
///         _: &Node,
///         badge: &Badge,
///         _: &mut RenderContext<'_>,
///         output: &mut Writer,
///     ) {
///         output.write_str(badge.0);
///     }
/// }
///
/// let mut md = MarkdownIt::empty();
/// md.add_renderer::<Badge, _>("html", BadgeRenderer);
/// let document = Document::new(Badge("new"));
/// assert_eq!(md.render_document(&document, "html"), "new");
/// ```
pub trait NodeRenderer<T: NodeValue>: Send + Sync + 'static {
    fn render(&self, node: &Node, value: &T, context: &mut RenderContext<'_>, output: &mut Writer);
}

pub(super) trait ErasedNodeRenderer: Send + Sync {
    fn render(&self, node: &Node, context: &mut RenderContext<'_>, output: &mut Writer);
}

// --- machinery ---

#[derive(Default, Clone)]
pub(super) enum TextRendererFastPath {
    #[default]
    None,
    BuiltinHtml,
    Custom(std::sync::Arc<dyn ErasedNodeRenderer>),
}

/// Renderers for one output format, keyed by payload `TypeId`.
///
/// `text` caches the `Text` renderer so the hot traversal can skip the map
/// lookup. It must always mirror `map`: [`insert`](Self::insert) and
/// [`remove`](Self::remove) are its only writers, which is why `len` and
/// `is_empty` deliberately ignore it.
#[derive(Default, Clone)]
pub(super) struct FormatRenderers {
    map: HashMap<TypeId, std::sync::Arc<dyn ErasedNodeRenderer>, BuildHasherDefault<TypeIdHasher>>,
    text: TextRendererFastPath,
}

impl FormatRenderers {
    pub(super) fn len(&self) -> usize {
        self.map.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub(super) fn contains_key(&self, key: &TypeId) -> bool {
        self.map.contains_key(key)
    }

    #[inline]
    pub(super) fn get(&self, key: &TypeId) -> Option<&std::sync::Arc<dyn ErasedNodeRenderer>> {
        self.map.get(key)
    }

    #[inline]
    pub(super) fn text_fast_path(&self) -> &TextRendererFastPath {
        &self.text
    }

    pub(super) fn insert<T: NodeValue, R: NodeRenderer<T>>(&mut self, renderer: R) -> bool {
        let erased: std::sync::Arc<dyn ErasedNodeRenderer> =
            std::sync::Arc::new(TypedNodeRenderer::<T, R> {
                renderer,
                marker: PhantomData,
            });
        if TypeId::of::<T>() == TypeId::of::<crate::document::Text>() {
            // Exact-type match: wrapping `HtmlTextRenderer` in a newtype
            // silently degrades to `Custom` (still correct, just slower).
            if TypeId::of::<R>() == TypeId::of::<super::HtmlTextRenderer>() {
                self.text = TextRendererFastPath::BuiltinHtml;
            } else {
                self.text = TextRendererFastPath::Custom(std::sync::Arc::clone(&erased));
            }
        }
        self.map.insert(TypeId::of::<T>(), erased).is_some()
    }

    pub(super) fn remove(&mut self, key: &TypeId) -> bool {
        if *key == TypeId::of::<crate::document::Text>() {
            self.text = TextRendererFastPath::None;
        }
        self.map.remove(key).is_some()
    }
}

pub(super) struct TypedNodeRenderer<T, R> {
    pub(super) renderer: R,
    pub(super) marker: PhantomData<fn() -> T>,
}

impl<T, R> ErasedNodeRenderer for TypedNodeRenderer<T, R>
where
    T: NodeValue,
    R: NodeRenderer<T>,
{
    fn render(&self, node: &Node, context: &mut RenderContext<'_>, output: &mut Writer) {
        let value = node
            .cast::<T>()
            .expect("renderer registry type and payload type must agree");
        self.renderer.render(node, value, context, output);
    }
}
