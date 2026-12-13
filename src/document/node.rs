use std::any::TypeId;

use super::data::NodeData;
use super::{NodeChildren, NodeId};
use crate::common::extset::NodeExtSet;
use crate::document::{HtmlAttributes, NodeValue};

/// Data for one document node.
#[derive(Debug)]
pub struct Node {
    pub(super) id: NodeId,
    pub(super) parent: Option<NodeId>,
    pub(super) children: NodeChildren,
    pub(super) data: NodeData,
}

impl Node {
    /// Return this node's [`NodeId`] within its owning document.
    #[inline]
    pub fn id(&self) -> NodeId {
        self.id
    }

    /// Return this node's parent ID, or `None` if detached or the document root.
    #[inline]
    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// Return this node's ordered direct child IDs.
    #[inline]
    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    /// Best-effort source offsets for this node.
    ///
    /// This is an unvalidated hint that may refer to a stale or invalid range.
    /// Validate with `source.get(start..end)` against the normalized input
    /// before slicing.
    #[cfg(feature = "sourcemap")]
    #[inline]
    pub fn srcmap(&self) -> Option<crate::common::sourcemap::SourcePos> {
        self.data.srcmap
    }

    /// Set or clear the unvalidated source hint. Prefer
    /// [`EditBatch::set_source_map`](crate::document::edit::EditBatch::set_source_map) in edit batches.
    #[cfg(feature = "sourcemap")]
    #[inline]
    pub fn set_srcmap(&mut self, srcmap: Option<crate::common::sourcemap::SourcePos>) {
        self.data.srcmap = srcmap;
    }

    /// Whether this node is an internal transparent wrapper.
    ///
    /// Transparent nodes render their children in every format, including when
    /// they have no children.
    #[inline]
    pub(crate) fn is_transparent(&self) -> bool {
        self.data.transparent
    }

    #[inline]
    pub(crate) fn set_transparent(&mut self, transparent: bool) {
        self.data.transparent = transparent;
    }

    /// Borrow this node's extension set.
    #[inline]
    pub fn ext(&self) -> &NodeExtSet {
        &self.data.ext
    }

    /// Mutably borrow this node's extension set.
    #[inline]
    pub fn ext_mut(&mut self) -> &mut NodeExtSet {
        &mut self.data.ext
    }

    /// Borrow this node's HTML attributes.
    #[inline]
    pub fn attrs(&self) -> &HtmlAttributes {
        self.data.attrs()
    }

    /// Mutably borrow this node's HTML attributes.
    #[inline]
    pub fn attrs_mut(&mut self) -> &mut HtmlAttributes {
        self.data.attrs_mut()
    }

    /// Return the payload's Rust type name.
    pub fn name(&self) -> &'static str {
        // it's slightly more complicated, doesn't do inlining
        self.data.name()
    }

    /// Return `true` if this node's payload has concrete type `T`.
    #[inline]
    pub fn is<T: NodeValue>(&self) -> bool {
        self.data.is::<T>()
    }

    /// Downcast and borrow this node's payload as `T`.
    #[inline]
    pub fn cast<T: NodeValue>(&self) -> Option<&T> {
        self.data.cast::<T>()
    }

    /// Downcast and mutably borrow this node's payload as `T`.
    #[inline]
    pub fn cast_mut<T: NodeValue>(&mut self) -> Option<&mut T> {
        self.data.cast_mut::<T>()
    }

    #[inline]
    pub(crate) fn as_text(&self) -> Option<&crate::document::Text> {
        self.data.as_text()
    }

    #[inline]
    pub(crate) fn type_id(&self) -> TypeId {
        self.data.type_id()
    }
}
