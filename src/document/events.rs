use std::iter::FusedIterator;

use super::{Document, Node, NodeId};

/// One step in a depth-first structural traversal.
///
/// Nodes with children produce a balanced `Enter` / `Exit` pair. Nodes
/// without children produce exactly one `Leaf` event.
#[derive(Clone, Copy, Debug)]
pub enum StructuralEvent<'a> {
    Enter(&'a Node),
    Leaf(&'a Node),
    Exit(&'a Node),
}

impl<'a> StructuralEvent<'a> {
    pub fn node(&self) -> &'a Node {
        match self {
            Self::Enter(node) | Self::Leaf(node) | Self::Exit(node) => node,
        }
    }
}

#[derive(Clone, Debug)]
struct EventFrame<'a> {
    node: &'a Node,
    children: std::slice::Iter<'a, NodeId>,
}

/// Lazy depth-first iterator over a document subtree.
///
/// The iterator allocates only a stack proportional to the current nesting
/// depth. The document's parent/children links remain the sole structural
/// source of truth.
#[derive(Debug)]
struct StructuralEventIter<'a> {
    document: &'a Document,
    stack: Vec<EventFrame<'a>>,
    pending: Option<StructuralEvent<'a>>,
}

impl<'a> Iterator for StructuralEventIter<'a> {
    type Item = StructuralEvent<'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if let Some(event) = self.pending.take() {
            return Some(event);
        }

        let frame = self.stack.last_mut()?;
        let node = frame.node;

        if let Some(&child) = frame.children.next() {
            let child = self
                .document
                .arena
                .get(child)
                .expect("document tree is internally valid");
            let children = child.children();
            if children.is_empty() {
                return Some(StructuralEvent::Leaf(child));
            }
            self.stack.push(EventFrame {
                node: child,
                children: children.iter(),
            });
            return Some(StructuralEvent::Enter(child));
        }

        self.stack.pop();
        Some(StructuralEvent::Exit(node))
    }
}

impl FusedIterator for StructuralEventIter<'_> {}

impl Document {
    /// Lazily traverse a node and its descendants in depth-first order,
    /// yielding balanced [`StructuralEvent::Enter`] / [`StructuralEvent::Exit`]
    /// pairs for containers and [`StructuralEvent::Leaf`] for leaf nodes.
    ///
    /// Prefer [`Document::subtree`] or [`Document::subtree_with_depth`] when
    /// only preorder traversal is needed. Use `events` when you need explicit
    /// container exit boundaries (for example, tracking nested scopes or
    /// collecting nodes in postorder).
    ///
    /// ```
    /// use markdown_it::MarkdownIt;
    /// use markdown_it::document::{StructuralEvent, Text};
    /// use markdown_it::plugins::cmark::inline::emphasis::Em;
    ///
    /// let doc = MarkdownIt::new().parse("a *b* c");
    /// let mut em_depth = 0usize;
    /// let mut emphasized = Vec::new();
    /// for event in doc.events(doc.root()) {
    ///     match event {
    ///         StructuralEvent::Enter(node) if node.is::<Em>() => em_depth += 1,
    ///         StructuralEvent::Exit(node) if node.is::<Em>() => em_depth -= 1,
    ///         StructuralEvent::Leaf(node) if em_depth > 0 => {
    ///             if let Some(text) = node.cast::<Text>() {
    ///                 emphasized.push(text.as_str());
    ///             }
    ///         }
    ///         _ => {}
    ///     }
    /// }
    /// assert_eq!(emphasized, ["b"]);
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if `root` is invalid or stale.
    #[inline]
    #[track_caller]
    pub fn events(
        &self,
        root: NodeId,
    ) -> impl FusedIterator<Item = StructuralEvent<'_>> + std::fmt::Debug + '_ {
        let root = self.node(root);
        let children = root.children();
        let (stack, pending) = if children.is_empty() {
            (Vec::new(), Some(StructuralEvent::Leaf(root)))
        } else {
            let mut stack = Vec::with_capacity(16);
            stack.push(EventFrame {
                node: root,
                children: children.iter(),
            });
            (stack, Some(StructuralEvent::Enter(root)))
        };
        StructuralEventIter {
            document: self,
            stack,
            pending,
        }
    }
}
