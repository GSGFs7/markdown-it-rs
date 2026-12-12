use crate::document::{Document, NodeId, Text};
use crate::parser::core::{CoreRule, CoreState};

/// Post-inline core rule that drops empty `Text` nodes and merges adjacent
/// `Text` siblings left by core/plugin edits.
#[derive(Debug, Default)]
pub(crate) struct EmphasisCleanup;

impl CoreRule for EmphasisCleanup {
    const NAMES: &'static [&'static str] = &["emphasis_cleanup"];

    fn run(&self, state: &mut CoreState<'_>) {
        let document = &mut *state.document;
        document.finish_cleanup_tracking(|document, node| {
            if needs_cleanup(document, node) {
                document.rewrite_children(node, |document, children| {
                    fragments_join_children(document, children);
                });
            }
        });

        #[cfg(debug_assertions)]
        {
            for node in document
                .subtree(document.root())
                .filter(|node| !node.children().is_empty())
            {
                debug_assert!(
                    !needs_cleanup(document, node.id()),
                    "dirty-parent tracking missed node {:?} ({})",
                    node.id(),
                    node.name(),
                );
            }
        }
    }
}

/// Most containers already have their final children. Avoid detaching and
/// reattaching them unless the fragment pass would actually change something.
pub(super) fn needs_cleanup(document: &Document, parent: NodeId) -> bool {
    let mut previous_is_text = false;
    for &child in document.children(parent) {
        let text = document.node(child).cast::<Text>();
        if text.is_some_and(|text| text.as_str().is_empty() || previous_is_text) {
            return true;
        }
        previous_is_text = text.is_some();
    }
    false
}

/// Merge adjacent text nodes and drop empty text nodes in place.
pub(crate) fn fragments_join_children(document: &mut Document, nodes: &mut Vec<NodeId>) {
    let mut write = 0;
    for read in 0..nodes.len() {
        let id = nodes[read];

        if document
            .node(id)
            .cast::<Text>()
            .is_some_and(|text| text.as_str().is_empty())
        {
            document.discard_node(id);
            continue;
        }

        if write > 0
            && document.node(nodes[write - 1]).is::<Text>()
            && document.node(id).is::<Text>()
        {
            merge_text_into(document, nodes[write - 1], id);
        } else {
            nodes[write] = id;
            write += 1;
        }
    }

    nodes.truncate(write);
}

/// Append `source`'s text and source map into `target`, then discard `source`.
pub(super) fn merge_text_into(document: &mut Document, target: NodeId, source: NodeId) {
    #[cfg(feature = "sourcemap")]
    let added_map = document.node(source).srcmap();
    let content = std::mem::take(document.value_mut::<Text>(source).unwrap().content_mut());
    document
        .value_mut::<Text>(target)
        .unwrap()
        .content_mut()
        .push_str(&content);
    #[cfg(feature = "sourcemap")]
    extend_text_srcmap(document, target, added_map);
    document.discard_node(source);
}

/// Extend `target`'s source map end when both maps are present and ordered.
#[cfg(feature = "sourcemap")]
pub(super) fn extend_text_srcmap(
    document: &mut Document,
    target: NodeId,
    added: Option<crate::common::sourcemap::SourcePos>,
) {
    if let (Some(first), Some(last)) = (document.node(target).srcmap(), added) {
        let (start, _) = first.get_byte_offsets();
        let (_, end) = last.get_byte_offsets();
        if start <= end {
            document
                .node_mut(target)
                .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(start, end)));
        }
    }
}
