//! Arena-backed Markdown AST, structured editing, and text projections.
//!
//! A [`Document`] owns an arena of [`Node`]s addressed by generational
//! [`NodeId`]s. Structural edits operate directly on [`Document`]; deferred
//! content edits use [`edit::EditBatch`], and read-only character streams use
//! [`text::TextEvents`].

mod arena;
mod children;
mod cleanup;
mod data;
pub mod edit;
mod events;
mod node;
mod root;
mod structure;
pub mod text;
mod traversal;
mod value;

use self::arena::Arena;
pub use self::arena::NodeId;
pub(crate) use self::children::NodeChildren;
pub use self::events::StructuralEvent;
pub use self::node::Node;
pub use self::root::Root;
pub use self::text::{Text, TextSpecial};
pub use self::value::{HtmlAttribute, HtmlAttributes, NodeValue};

/// A parsed Markdown document backed by a generational node arena.
///
/// All [`NodeId`]s are document-local. Unless noted otherwise (such as
/// [`Document::get_node`]), methods taking a `NodeId` panic if the ID is
/// unknown or stale. Structural attachment methods (`push_child`,
/// `insert_before`, `insert_after`, `replace_node`, `wrap_children`,
/// `replace_children`) also forbid ancestor cycles, which are checked when
/// debug assertions are enabled.
///
/// ## Choosing a traversal method
///
/// - [`Document::subtree`] — default lazy depth-first preorder iterator
///   yielding `&Node`.
/// - [`Document::subtree_with_depth`] — preorder iterator yielding
///   `(&Node, usize)` with nesting depth relative to `root` (`0`).
/// - [`Document::walk`] — callback shorthand over [`Document::subtree`]
///   yielding [`NodeId`]s (convenient when collecting IDs for later edits).
/// - [`Document::events`] — balanced [`StructuralEvent::Enter`] /
///   [`StructuralEvent::Leaf`] / [`StructuralEvent::Exit`] stream for
///   scope tracking or postorder work.
/// - [`Document::text_events`] / [`Document::text_events_from`] — lazy
///   character-level text projection across the document or a subtree.
#[derive(Debug)]
pub struct Document {
    source_len: usize,
    arena: Arena<Node>,
    root: NodeId,
    // TODO: other limit
    // Shared by all inline sessions, including those parsing separate blocks.
    remaining_reference_bytes: usize,
    /// Candidate parents that may require fragment cleanup (empty `Text` or
    /// adjacent `Text` children). Present only before cleanup.
    dirty_cleanup_parents: Option<Vec<NodeId>>,
}

impl Document {
    /// Create a document with its root allocated directly in the arena.
    ///
    /// The root may contain any [`NodeValue`]; it starts with no children,
    /// attributes, extensions, or source mapping. Add nodes with
    /// [`Self::create_node`] and [`Self::push_child`].
    ///
    /// ```
    /// use markdown_it::document::{Document, Root, Text};
    ///
    /// let mut document = Document::new(Root::new());
    /// let text = document.create_node(Text::new("hello"));
    /// document.push_child(document.root(), text);
    /// assert_eq!(document.parent(text), Some(document.root()));
    /// ```
    pub fn new<T: NodeValue>(value: T) -> Self {
        Self::with_source_len(0, value)
    }

    /// Create a document with a known normalized source byte length.
    pub fn with_source_len<T: NodeValue>(source_len: usize, value: T) -> Self {
        let mut arena = Arena::new();
        let root = arena.insert_with(|id| Node {
            id,
            parent: None,
            children: NodeChildren::new(),
            data: self::data::NodeData::new(value),
        });
        Self {
            remaining_reference_bytes: source_len.max(100_000),
            source_len,
            arena,
            root,
            dirty_cleanup_parents: None,
        }
    }

    pub(crate) fn reserve_reference_bytes(&mut self, bytes: usize) -> Option<()> {
        self.remaining_reference_bytes = self.remaining_reference_bytes.checked_sub(bytes)?;
        Some(())
    }

    pub(crate) fn restore_reference_bytes(&mut self, bytes: usize) {
        self.remaining_reference_bytes += bytes;
    }

    /// Allocate a detached node. Attach it with `push_child` before exposing the document.
    ///
    /// The returned ID belongs to this document and becomes stale if the node
    /// is removed, discarded, or replaced.
    pub fn create_node<T: NodeValue>(&mut self, value: T) -> NodeId {
        self.arena.insert_with(|id| Node {
            id,
            parent: None,
            children: NodeChildren::new(),
            data: data::NodeData::new(value),
        })
    }

    /// ID of the document root, which remains present for the document's life.
    pub fn root(&self) -> NodeId {
        self.root
    }

    /// Number of live nodes.
    pub fn len(&self) -> usize {
        self.arena.len()
    }

    /// Whether the `Document` holds no live nodes.
    pub fn is_empty(&self) -> bool {
        self.arena.len() == 0
    }

    /// Return a node if its slot and generation are still valid in this document.
    ///
    /// IDs are document-local; see [`NodeId`].
    pub fn get_node(&self, id: NodeId) -> Option<&Node> {
        self.arena.get(id)
    }

    /// Access a node by its [`NodeId`] in this document.
    ///
    /// # Panics
    ///
    /// Panics if `id` is invalid or stale.
    #[inline]
    #[track_caller]
    pub fn node(&self, id: NodeId) -> &Node {
        match self.arena.get(id) {
            Some(node) => node,
            None => invalid_node_id(id),
        }
    }

    /// Mutably access a node by its [`NodeId`] in this document.
    ///
    /// # Panics
    ///
    /// Panics if `id` is invalid or stale.
    #[inline]
    #[track_caller]
    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        if self.is_tracking_cleanup() {
            if let Some(parent) = self.note_node_mut_for_cleanup(id) {
                self.mark_cleanup_dirty_cold(parent);
            }
        }
        self.node_mut_untracked(id)
    }

    /// Internal mutable access without triggering cleanup dirty-parent tracking.
    ///
    /// Callers in `document` are responsible for updating cleanup state if their
    /// mutation can introduce unresolved fragments, empty `Text`, or adjacent `Text`.
    #[inline]
    #[track_caller]
    fn node_mut_untracked(&mut self, id: NodeId) -> &mut Node {
        match self.arena.get_mut(id) {
            Some(node) => node,
            None => invalid_node_id(id),
        }
    }

    /// Replace a node's stored payload data while keeping cleanup tracking in sync.
    #[inline]
    #[track_caller]
    fn replace_node_data(&mut self, id: NodeId, replacement: data::NodeData) {
        let node = self.node_mut_untracked(id);
        let parent = node.parent;
        node.data.replace_value(replacement);
        if let Some(parent) = parent {
            self.mark_cleanup_dirty(parent);
        }
    }

    /// Borrow a node's payload as `T`, returning `None` on type mismatch.
    ///
    /// # Panics
    ///
    /// Panics if `id` is invalid or stale.
    #[inline]
    #[track_caller]
    pub fn value<T: NodeValue>(&self, id: NodeId) -> Option<&T> {
        self.node(id).cast::<T>()
    }

    /// Mutably borrow a node's payload as `T` without changing its type or identity.
    ///
    /// # Panics
    ///
    /// Panics if `id` is invalid or stale.
    #[inline]
    #[track_caller]
    pub fn value_mut<T: NodeValue>(&mut self, id: NodeId) -> Option<&mut T> {
        self.node_mut(id).cast_mut::<T>()
    }

    /// Return the parent of a node, or `None` for the document root.
    ///
    /// # Panics
    ///
    /// Panics if `id` is invalid or stale.
    #[inline]
    #[track_caller]
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent()
    }

    /// Return the ordered children of a node.
    ///
    /// # Panics
    ///
    /// Panics if `id` is invalid or stale.
    #[inline]
    #[track_caller]
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.node(id).children()
    }

    /// Visit `root` and its descendants in preorder, passing each [`NodeId`] to `visit`.
    ///
    /// This is a callback shorthand over [`Document::subtree`] (memory scales
    /// with nesting depth). Prefer [`Document::subtree`] when you want `&Node`,
    /// iterator adapters, or early `break`; use [`Document::events`] when you
    /// need balanced enter/exit notifications. Collect IDs during the walk and
    /// apply structural edits afterward.
    ///
    /// ```
    /// use markdown_it::MarkdownIt;
    ///
    /// let document = MarkdownIt::new().parse("hello");
    /// let mut visited = Vec::new();
    /// document.walk(document.root(), |id| visited.push(id));
    ///
    /// assert_eq!(visited[0], document.root());
    /// assert_eq!(visited.len(), document.len());
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if `root` is invalid or stale.
    #[track_caller]
    pub fn walk(&self, root: NodeId, mut visit: impl FnMut(NodeId)) {
        for node in self.subtree(root) {
            visit(node.id());
        }
    }

    /// Attach a detached `child` to `parent`.
    ///
    /// # Panics
    ///
    /// Panics if either ID is invalid, `child` is already attached or is the
    /// root, or `parent` equals `child`. Ancestor cycles panic only when debug
    /// assertions are enabled.
    #[track_caller]
    pub fn push_child(&mut self, parent: NodeId, child: NodeId) {
        self.check_attachment(parent, child);

        let child_state = {
            let node = self.node_mut_untracked(child);
            node.parent = Some(parent);
            node.data.fragment_state
        };

        self.note_child_pushed_for_cleanup(parent, child_state);
        self.node_mut_untracked(parent).children.push(child);
    }

    /// Byte length of the normalized source (`0` when created with [`Document::new`]).
    #[inline]
    pub fn source_len(&self) -> usize {
        self.source_len
    }

    /// Detach all children of `parent`, preserving their order, IDs, metadata,
    /// and subtrees.
    ///
    /// Reattach them with [`Self::push_child`] or [`Self::replace_children`],
    /// or delete them with [`Self::discard_node`].
    ///
    /// # Panics
    ///
    /// Panics if `parent` is invalid or stale.
    pub fn take_children(&mut self, parent: NodeId) -> Vec<NodeId> {
        let children = std::mem::take(&mut self.node_mut_untracked(parent).children).into_vec();
        for &child in &children {
            self.node_mut_untracked(child).parent = None;
        }
        children
    }

    pub(crate) fn take_children_storage(&mut self, parent: NodeId) -> NodeChildren {
        let children = std::mem::take(&mut self.node_mut_untracked(parent).children);
        for &child in children.as_slice() {
            self.node_mut_untracked(child).parent = None;
        }
        children
    }

    #[inline]
    fn debug_assert_detachable(&self, parent: NodeId, child: NodeId) {
        debug_assert_ne!(child, self.root, "cannot attach the document root");
        debug_assert_ne!(child, parent, "cannot attach a node to itself");
        debug_assert!(self.node(child).parent.is_none(), "child must be detached");
    }

    /// Attach an ordered sequence of detached children to an empty `parent`.
    pub(crate) fn attach_children(&mut self, parent: NodeId, children: impl Into<NodeChildren>) {
        let children = children.into();
        debug_assert!(
            self.children(parent).is_empty(),
            "parent must have no children"
        );

        let mut iter = children.iter();
        let mut prev_is_text = false;
        let mut dirty = false;
        if self.is_tracking_cleanup() {
            for &child in &mut iter {
                self.debug_assert_detachable(parent, child);
                let child_node = self.node_mut_untracked(child);
                child_node.parent = Some(parent);
                if child_node
                    .data
                    .fragment_state
                    .advance_sibling_scan(&mut prev_is_text)
                {
                    dirty = true;
                    break;
                }
            }
        }
        // Link the remaining children when tracking is disabled or the parent
        // is already known to be dirty.
        for &child in iter {
            self.debug_assert_detachable(parent, child);
            self.node_mut_untracked(child).parent = Some(parent);
        }

        self.node_mut_untracked(parent).children = children;
        if dirty {
            self.mark_cleanup_dirty(parent);
        }
    }

    /// Detach `parent`'s children, run `rewrite`, then reattach the result.
    ///
    /// Children removed by `rewrite` must be discarded by the caller before
    /// `rewrite` returns; the resulting sequence is reattached in order.
    pub(crate) fn rewrite_children<R>(
        &mut self,
        parent: NodeId,
        rewrite: impl FnOnce(&mut Document, &mut Vec<NodeId>) -> R,
    ) -> R {
        let mut children = self.take_children(parent);
        let result = rewrite(self, &mut children);
        self.attach_children(parent, children);
        result
    }

    /// Release unused arena slots at the end of the backing storage.
    pub(crate) fn trim_unused_tail(&mut self) {
        self.arena.trim_unused_tail();
    }
}

#[cold]
#[inline(never)]
#[track_caller]
fn invalid_node_id(id: NodeId) -> ! {
    panic!("invalid or stale node ID: {id:?}")
}

#[cfg(test)]
mod tests;
