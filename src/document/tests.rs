use super::*;
use crate::document::text::TextProjectionKind;
use crate::document::{Root, Text};

#[derive(Debug)]
struct TestBlock;

#[test]
fn arena_construction_preserves_tree_and_payloads() {
    let mut document = Document::new(Root::new());
    let root = document.root();
    let paragraph = document.create_node(TestBlock);
    let text = document.create_node(Text::new("hello"));
    document.push_child(paragraph, text);
    document.push_child(root, paragraph);
    let root_id = document.root();
    let paragraph_id = document.children(root_id)[0];
    let text_id = document.children(paragraph_id)[0];

    assert_eq!(document.source_len(), 0);
    assert_eq!(document.len(), 3);
    assert_eq!(document.parent(root_id), None);
    assert_eq!(document.parent(text_id), Some(paragraph_id));
    assert_eq!(
        document.node(text_id).cast::<Text>().unwrap().as_str(),
        "hello"
    );
}

#[test]
fn subtree_traversal_orders_nodes_in_preorder_and_postorder() {
    let mut document = Document::new(Root::new());
    let root = document.root();
    let paragraph = document.create_node(TestBlock);
    let text = document.create_node(Text::new("first"));
    document.push_child(paragraph, text);
    let text = document.create_node(Text::new("second"));
    document.push_child(paragraph, text);
    document.push_child(root, paragraph);
    let root = document.root();
    let paragraph = document.children(root)[0];
    let children = document.children(paragraph);
    let preorder: Vec<_> = document
        .subtree_with_depth(root)
        .map(|(node, depth)| (node.id(), depth))
        .collect();
    assert_eq!(
        preorder,
        [
            (root, 0),
            (paragraph, 1),
            (children[0], 2),
            (children[1], 2)
        ]
    );

    let mut postorder = Vec::new();
    document.walk_postorder(root, |node| postorder.push(node.id()));
    assert_eq!(postorder, [children[0], children[1], paragraph, root]);

    let events: Vec<_> = document
        .events(root)
        .map(|event| match event {
            StructuralEvent::Enter(node) => ("enter", node.id()),
            StructuralEvent::Leaf(node) => ("leaf", node.id()),
            StructuralEvent::Exit(node) => ("exit", node.id()),
        })
        .collect();
    assert_eq!(
        events,
        [
            ("enter", root),
            ("enter", paragraph),
            ("leaf", children[0]),
            ("leaf", children[1]),
            ("exit", paragraph),
            ("exit", root),
        ]
    );
}

#[test]
fn subtree_can_start_at_a_container_or_leaf() {
    let mut document = Document::new(Root::new());
    let root = document.root();
    let paragraph = document.create_node(TestBlock);
    let text = document.create_node(Text::new("hello"));
    document.push_child(paragraph, text);
    document.push_child(root, paragraph);
    let paragraph = document.children(document.root())[0];
    let text = document.children(paragraph)[0];

    let descendants: Vec<_> = document
        .subtree_with_depth(paragraph)
        .map(|(node, depth)| (node.id(), depth))
        .collect();
    assert_eq!(descendants, [(paragraph, 0), (text, 1)]);
    assert_eq!(
        document.subtree(text).map(Node::id).collect::<Vec<_>>(),
        [text]
    );
    assert_eq!(
        document
            .events(text)
            .map(|event| matches!(event, StructuralEvent::Leaf(node) if node.id() == text))
            .collect::<Vec<_>>(),
        [true]
    );
}

#[test]
fn invalid_node_access_panics_in_all_builds() {
    fn transparent_text_projection<'a>(_: &'a Document, _: &'a Node) -> TextProjectionKind<'a> {
        TextProjectionKind::Transparent
    }

    let mut document = Document::new(Root::new());
    let root = document.root();
    for content in ["old", "kept"] {
        let text = document.create_node(Text::new(content));
        document.push_child(root, text);
    }
    let old = document.children(document.root())[0];
    let kept = document.children(document.root())[1];

    document.remove_node(old);
    let new = document.create_node(Text::new("new"));
    document.insert_before(kept, new);
    let new = document.children(document.root())[0];
    assert_eq!(old.slot(), new.slot());
    assert_ne!(old.generation(), new.generation());
    assert!(document.get_node(new).is_some());
    assert_eq!(document.parent(document.root()), None);

    let unknown = NodeId {
        slot: u32::MAX,
        generation: std::num::NonZeroU32::MIN,
    };
    let accessors: [fn(&Document, NodeId); 7] = [
        |d, id| {
            let _ = d.node(id);
        },
        |d, id| {
            let _ = d.parent(id);
        },
        |d, id| {
            let _ = d.children(id);
        },
        |d, id| {
            let _ = d.subtree(id);
        },
        |d, id| {
            let _ = d.subtree_with_depth(id);
        },
        |d, id| {
            let _ = d.events(id);
        },
        |d, id| {
            let _ = d.text_events_from(id, transparent_text_projection);
        },
    ];
    for id in [old, unknown] {
        assert!(document.get_node(id).is_none());
        for access in accessors {
            let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                access(&document, id);
            }))
            .expect_err("invalid node access must panic");
            let message = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("");
            assert!(message.contains("invalid or stale node ID"));
        }
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = document.node_mut(id);
            }))
            .is_err()
        );
    }
    assert_eq!(document.node(new).cast::<Text>().unwrap().as_str(), "new");
}

#[test]
fn node_data_is_preserved_when_attaching_children() {
    #[derive(Debug)]
    struct Payload(String);

    #[derive(Debug)]
    struct Metadata(String);

    let mut document = Document::new(Payload("payload".into()));
    let root = document.root();
    #[cfg(feature = "sourcemap")]
    document
        .node_mut(root)
        .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(0, 3)));
    document
        .node_mut(root)
        .attrs_mut()
        .push(("class".into(), "kept".into()));
    document
        .node_mut(root)
        .ext_mut()
        .insert(Metadata("metadata".into()));
    let child = document.create_node(Text::new("abc"));
    document.push_child(root, child);

    fn assert_document(document: &Document) {
        let root = document.node(document.root());
        assert_eq!(root.cast::<Payload>().unwrap().0, "payload");
        assert!(root.cast::<Text>().is_none());
        #[cfg(feature = "sourcemap")]
        assert_eq!(root.srcmap().unwrap().get_byte_offsets(), (0, 3));
        assert_eq!(root.attrs(), &vec![("class".into(), "kept".into())]);
        assert_eq!(root.ext().get::<Metadata>().unwrap().0, "metadata");
        assert_eq!(root.children().len(), 1);
        let child = document.node(root.children()[0]);
        assert_eq!(child.parent(), Some(root.id()));
        assert_eq!(child.cast::<Text>().unwrap().as_str(), "abc");
    }

    assert_document(&document);
}

#[test]
fn arena_builder_moves_ids_and_metadata_without_recreating_nodes() {
    let mut document = Document::new(Root::new());
    let left = document.create_node(TestBlock);
    let right = document.create_node(TestBlock);
    let text = document.create_node(Text::new("hello"));
    #[cfg(feature = "sourcemap")]
    let map = crate::common::sourcemap::SourcePos::new(0, 5);
    #[cfg(feature = "sourcemap")]
    document.node_mut(text).set_srcmap(Some(map));
    document
        .node_mut(text)
        .attrs_mut()
        .push(("class".into(), "kept".into()));
    document.push_child(left, text);
    document.push_child(document.root(), left);
    document.push_child(document.root(), right);

    let children = document.take_children(left);
    assert_eq!(document.parent(text), None);
    document.attach_children(right, children);
    assert_eq!(document.children(right), &[text]);
    assert_eq!(document.parent(text), Some(right));
    #[cfg(feature = "sourcemap")]
    assert_eq!(document.node(text).srcmap(), Some(map));
    assert_eq!(document.node(text).attrs()[0].1, "kept");

    let removed = document.take_children(document.root());
    document.discard_node(removed[0]);
    document.discard_node(removed[1]);
    assert_eq!(document.len(), 1);
    assert!(document.get_node(left).is_none());
    assert!(document.get_node(right).is_none());
    assert!(document.get_node(text).is_none());
}

#[test]
#[cfg(debug_assertions)]
fn arena_builder_rejects_cycles_before_modifying_links() {
    let mut document = Document::new(Root::new());
    let outer = document.create_node(TestBlock);
    let inner = document.create_node(TestBlock);
    document.push_child(outer, inner);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        document.push_child(inner, outer);
    }));
    assert!(result.is_err());
    assert_eq!(document.parent(outer), None);
    assert_eq!(document.parent(inner), Some(outer));
    assert!(document.children(inner).is_empty());
}

#[test]
fn walk_visits_root_and_descendants_in_preorder() {
    let mut document = Document::new(Root::new());
    let root = document.root();
    let first = document.create_node(TestBlock);
    let second = document.create_node(TestBlock);
    let nested = document.create_node(Text::new("nested"));
    document.push_child(second, nested);
    document.push_child(root, first);
    document.push_child(root, second);

    let mut visited = Vec::new();
    document.walk(root, |id| visited.push(id));

    assert_eq!(visited, [root, first, second, nested]);
}

#[test]
fn wrap_children_preserves_order_and_updates_parents() {
    let mut document = Document::new(Root::new());
    let root = document.root();
    let first = document.create_node(Text::new("first"));
    let second = document.create_node(Text::new("second"));
    let third = document.create_node(Text::new("third"));
    document.push_child(root, first);
    document.push_child(root, second);
    document.push_child(root, third);
    let wrapper = document.create_node(TestBlock);

    document.wrap_children(root, 1..3, wrapper);

    assert_eq!(document.children(root), &[first, wrapper]);
    assert_eq!(document.children(wrapper), &[second, third]);
    assert_eq!(document.parent(wrapper), Some(root));
    assert_eq!(document.parent(second), Some(wrapper));
    assert_eq!(document.parent(third), Some(wrapper));
}

#[test]
fn wrap_children_supports_an_empty_range() {
    let mut document = Document::new(Root::new());
    let root = document.root();
    let first = document.create_node(TestBlock);
    let second = document.create_node(TestBlock);
    document.push_child(root, first);
    document.push_child(root, second);
    let wrapper = document.create_node(TestBlock);

    document.wrap_children(root, 1..1, wrapper);

    assert_eq!(document.children(root), &[first, wrapper, second]);
    assert!(document.children(wrapper).is_empty());
}

#[test]
#[should_panic(expected = "start must not exceed its end")]
#[allow(clippy::reversed_empty_ranges)] // the invalid range is the test input
fn wrap_children_rejects_a_reversed_range() {
    let mut document = Document::new(Root::new());
    let root = document.root();
    let wrapper = document.create_node(TestBlock);
    document.wrap_children(root, 2..1, wrapper);
}

#[test]
#[should_panic(expected = "exceeds")]
fn wrap_children_rejects_an_out_of_bounds_range() {
    let mut document = Document::new(Root::new());
    let root = document.root();
    let wrapper = document.create_node(TestBlock);
    document.wrap_children(root, 0..1, wrapper);
}

#[test]
#[should_panic(expected = "child must be detached")]
fn wrap_children_rejects_an_attached_wrapper() {
    let mut document = Document::new(Root::new());
    let root = document.root();
    let child = document.create_node(TestBlock);
    let wrapper = document.create_node(TestBlock);
    document.push_child(root, child);
    document.push_child(root, wrapper);

    document.wrap_children(root, 0..1, wrapper);
}
