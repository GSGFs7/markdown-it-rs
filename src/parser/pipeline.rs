//! Deferred inline parsing after the block pass.

use crate::MarkdownIt;
use crate::common::extset::RootExtSet;
use crate::document::{Document, NodeId};
use crate::parser::inline::{InlineState, RuleSet};

/// Placeholder for inline content parsed after the block pass.
///
/// Some inline rule needs global context. For example:
///
/// ```markdown
/// [a link][ref]
///
/// [ref]: /url
/// ```
#[derive(Debug)]
pub(crate) struct PendingInline {
    pub(crate) content: String,
    pub(crate) mapping: crate::parser::inline::InlineMapping,
}

/// Resolve deferred content in place after collecting all block definitions.
///
/// Pending nodes must be resolved in source order: inline footnotes allocate
/// their numbers during this walk.
///
/// associated pathological test: `deferred_inline_siblings`
pub(super) fn resolve_pending_inline(
    document: &mut Document,
    md: &MarkdownIt,
    ruleset: &RuleSet,
    root_ext: &RootExtSet,
) {
    enum FrameReplacements {
        Empty,
        One(usize, crate::document::NodeChildren),
        Many(Vec<(usize, crate::document::NodeChildren)>),
    }

    impl FrameReplacements {
        fn push(&mut self, (index, nodes): (usize, crate::document::NodeChildren)) {
            match std::mem::replace(self, Self::Empty) {
                Self::Empty => *self = Self::One(index, nodes),
                Self::One(first_idx, first_nodes) => {
                    *self = Self::Many(vec![(first_idx, first_nodes), (index, nodes)]);
                }
                Self::Many(mut list) => {
                    list.push((index, nodes));
                    *self = Self::Many(list);
                }
            }
        }
    }

    /// stack frame
    struct Frame {
        parent: NodeId,
        next_child: usize,
        replacements: FrameReplacements,
    }

    impl Frame {
        fn new(parent: NodeId) -> Self {
            Self {
                parent,
                next_child: 0,
                replacements: FrameReplacements::Empty,
            }
        }

        /// replace PendingInline with real Inline node
        fn apply(self, document: &mut Document) {
            match self.replacements {
                FrameReplacements::Empty => {}
                FrameReplacements::One(pos, nodes) => {
                    document.rewrite_children(self.parent, |document, children| {
                        // An inline rule may have removed the child at this position.
                        if pos >= children.len() {
                            return;
                        }
                        let old_children = std::mem::take(children);
                        children.reserve(old_children.len() - 1 + nodes.len());
                        for (index, child) in old_children.into_iter().enumerate() {
                            if index == pos {
                                document.discard_node(child);
                                children.extend_from_slice(&nodes);
                            } else {
                                children.push(child);
                            }
                        }
                    });
                }
                FrameReplacements::Many(list) => {
                    document.rewrite_children(self.parent, |document, children| {
                        let mut replacements = list.into_iter().peekable();
                        let old_children = std::mem::take(children);
                        children.reserve(old_children.len());

                        for (index, child) in old_children.into_iter().enumerate() {
                            // if replacement position matches a child, rewrite it
                            match replacements.next_if(|(position, _)| *position == index) {
                                Some((_, nodes)) => {
                                    document.discard_node(child);
                                    children.extend_from_slice(&nodes);
                                }
                                None => children.push(child),
                            }
                        }
                    });
                }
            }
        }
    }

    let parse_pending = |document: &mut Document, node: NodeId| {
        let inline = document.value_mut::<PendingInline>(node)?;
        let content = std::mem::take(&mut inline.content);
        let mapping = std::mem::take(&mut inline.mapping);
        Some(InlineState::parse(
            document,
            content,
            mapping,
            md,
            ruleset,
            Some(root_ext),
        ))
    };

    // DFS + explicit stack
    // find PendingInline & parse it
    let mut stack = vec![Frame::new(document.root())];
    while let Some(frame) = stack.last_mut() {
        let index = frame.next_child;
        let Some(&child) = document.children(frame.parent).get(index) else {
            stack.pop().unwrap().apply(document);
            continue;
        };
        frame.next_child += 1;

        if let Some(nodes) = parse_pending(document, child) {
            // Inline rules can edit the parent. Only finish this frame early
            // if the first child is still the only slot to replace.
            if index == 0 && document.try_discard_only_child(frame.parent, child) {
                document.attach_children(frame.parent, nodes);
                stack.pop();
            } else {
                frame.replacements.push((index, nodes));
            }
        } else {
            match document.children(child) {
                [] => {}
                &[only_child] => {
                    if let Some(nodes) = parse_pending(document, only_child) {
                        if document.try_discard_only_child(child, only_child) {
                            document.attach_children(child, nodes);
                        } else {
                            let mut nested = Frame::new(child);
                            nested.next_child = 1;
                            nested.replacements.push((0, nodes));
                            stack.push(nested);
                        }
                    } else {
                        stack.push(Frame::new(child));
                    }
                }
                _ => stack.push(Frame::new(child)),
            }
        }
    }
}
