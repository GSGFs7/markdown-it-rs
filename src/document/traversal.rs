use std::iter::FusedIterator;

use super::{Document, Node, NodeId};

#[derive(Debug)]
struct Subtree<'a> {
    document: &'a Document,
    root: Option<&'a Node>,
    parents: Vec<(&'a Node, std::slice::Iter<'a, NodeId>)>,
}

impl<'a> Subtree<'a> {
    #[inline]
    #[track_caller]
    fn new(document: &'a Document, root: NodeId) -> Self {
        let root = document.node(root);
        let parents = if root.children().is_empty() {
            Vec::new()
        } else {
            Vec::with_capacity(16)
        };
        Self {
            document,
            root: Some(root),
            parents,
        }
    }

    #[inline]
    fn next_node<T>(
        &mut self,
        state: &mut T,
        mut finish_parent: impl FnMut(&mut T, &'a Node),
        descend: impl FnOnce(&mut T, &'a Node) -> bool,
    ) -> Option<(&'a Node, usize)> {
        let node = if let Some(root) = self.root.take() {
            root
        } else {
            loop {
                let (parent, children) = self.parents.last_mut()?;
                if let Some(&child) = children.next() {
                    break self
                        .document
                        .arena
                        .get(child)
                        .expect("document tree is internally valid");
                }
                finish_parent(state, parent);
                self.parents.pop();
            }
        };
        let depth = self.parents.len();
        let children = node.children();
        if descend(state, node) && !children.is_empty() {
            self.parents.push((node, children.iter()));
        }
        Some((node, depth))
    }
}

impl<'a> Iterator for Subtree<'a> {
    type Item = (&'a Node, usize);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.next_node(&mut (), |_, _| {}, |_, _| true)
    }
}

impl FusedIterator for Subtree<'_> {}

#[derive(Debug)]
struct Preorder<'a>(Subtree<'a>);

impl<'a> Iterator for Preorder<'a> {
    type Item = &'a Node;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|(node, _)| node)
    }
}

impl FusedIterator for Preorder<'_> {}

impl Document {
    /// Iterate over a node and its descendants in depth-first preorder.
    ///
    /// Use [`Document::subtree_with_depth`] if you also need nesting depth, or
    /// [`Document::events`] if you need balanced enter/exit notifications.
    ///
    /// ```
    /// use markdown_it::MarkdownIt;
    /// use markdown_it::document::Text;
    ///
    /// let doc = MarkdownIt::new().parse("hello *world*");
    /// let texts: Vec<_> = doc
    ///     .subtree(doc.root())
    ///     .filter_map(|node| node.cast::<Text>().map(Text::as_str))
    ///     .collect();
    /// assert_eq!(texts, ["hello ", "world"]);
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if `root` is invalid or stale.
    #[inline]
    #[track_caller]
    pub fn subtree(&self, root: NodeId) -> impl FusedIterator<Item = &Node> + std::fmt::Debug + '_ {
        Preorder(Subtree::new(self, root))
    }

    /// Iterate over a node and its descendants in preorder with their depths.
    ///
    /// The traversal root has depth zero. The iterator uses space proportional
    /// to the depth of the subtree. Use [`Document::subtree`] if depth is not
    /// needed, or [`Document::events`] if you need explicit exit events when
    /// leaving a container.
    ///
    /// ```
    /// use markdown_it::MarkdownIt;
    ///
    /// let doc = MarkdownIt::new().parse("hello");
    /// let depths: Vec<_> = doc
    ///     .subtree_with_depth(doc.root())
    ///     .map(|(_, depth)| depth)
    ///     .collect();
    /// assert_eq!(depths, [0, 1, 2]);
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if `root` is invalid or stale.
    #[inline]
    #[track_caller]
    pub fn subtree_with_depth(
        &self,
        root: NodeId,
    ) -> impl FusedIterator<Item = (&Node, usize)> + std::fmt::Debug + '_ {
        Subtree::new(self, root)
    }

    pub(crate) fn walk_postorder(&self, root: NodeId, mut visit: impl FnMut(&Node)) {
        let mut subtree = Subtree::new(self, root);
        while let Some((node, _)) =
            subtree.next_node(&mut visit, |visit, node| visit(node), |_, _| true)
        {
            if node.children().is_empty() {
                visit(node);
            }
        }
    }

    /// Walk roots in order, descending only where the visitor returns true.
    /// The finish callback runs after a visited parent's children.
    #[cfg(feature = "linkify")]
    pub(crate) fn walk_pruned<T>(
        &self,
        roots: &[NodeId],
        state: &mut T,
        mut visit: impl FnMut(&mut T, &Node) -> bool,
        mut finish_parent: impl FnMut(&mut T, &Node),
    ) {
        let mut subtree = Subtree {
            document: self,
            root: None,
            parents: Vec::new(),
        };
        for &root in roots {
            subtree.root = Some(self.node(root));
            while subtree
                .next_node(state, &mut finish_parent, &mut visit)
                .is_some()
            {}
        }
    }
}
