use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::document::{Root, Text};

#[test]
fn from_same_keeps_original_markup_when_content_changes() {
    for len in [smallstr::INLINE_CAP, smallstr::INLINE_CAP + 1] {
        let label = format!("{}雪", "a".repeat(len - '雪'.len_utf8()));
        let mut text = TextSpecial::from_same(label.clone(), "same");
        assert_eq!(text.info(), "same");
        assert_eq!(text.content(), label);
        text.set_content("edited");
        assert_eq!(text.markup(), label);
    }
}

#[derive(Debug)]
struct TestBlock;

#[derive(Debug)]
struct ReadOnlyText(String);

static CLASSIFICATIONS: AtomicUsize = AtomicUsize::new(0);

fn classify<'a>(document: &'a Document, node: &'a Node) -> TextProjectionKind<'a> {
    if let Some(text) = document.text(node.id()) {
        TextProjectionKind::Writable(text)
    } else if let Some(text) = node.cast::<ReadOnlyText>() {
        TextProjectionKind::ReadOnly(&text.0)
    } else if node.is::<TestBlock>() {
        TextProjectionKind::Boundary(TextBoundary::Space)
    } else {
        TextProjectionKind::Transparent
    }
}

fn count_classifications<'a>(_: &'a Document, _: &'a Node) -> TextProjectionKind<'a> {
    CLASSIFICATIONS.fetch_add(1, Ordering::Relaxed);
    TextProjectionKind::Transparent
}

fn document() -> Document {
    let mut document = Document::new(Root::new());
    let block = document.create_node(TestBlock);
    document.push_child(document.root(), block);
    let text = document.create_node(Text::new("a雪"));
    document.push_child(block, text);
    let read_only = document.create_node(ReadOnlyText("<q>".to_owned()));
    document.push_child(block, read_only);
    document
}

#[test]
fn projection_uses_node_ids_and_utf8_byte_offsets() {
    let document = document();
    let paragraph = document.children(document.root())[0];
    let text = document.children(paragraph)[0];
    let chars: Vec<_> = document
        .text_events(classify)
        .filter_map(|event| match event {
            TextEvent::Char {
                node,
                byte_offset,
                ch,
                writable,
                ..
            } => Some((node, byte_offset, ch, writable)),
            _ => None,
        })
        .collect();

    assert_eq!(chars[0], (text, 0, 'a', true));
    assert_eq!(chars[1], (text, 1, '雪', true));
    assert_eq!(chars[2].1, 0);
    assert_eq!(chars[2].2, '<');
    assert!(!chars[2].3);
}

#[test]
fn projection_order_depth_and_boundaries_are_stable() {
    let document = document();
    let root = document.root();
    let paragraph = document.children(root)[0];
    let children = document.children(paragraph);
    let events: Vec<_> = document.text_events(classify).collect();

    assert_eq!(
        events[0],
        TextEvent::Enter {
            node: root,
            nesting_level: 0
        }
    );
    assert_eq!(
        events[1],
        TextEvent::Enter {
            node: paragraph,
            nesting_level: 1,
        }
    );
    assert_eq!(events[2], TextEvent::Boundary(TextBoundary::Space));
    assert!(matches!(
        events[3],
        TextEvent::Enter { node, nesting_level: 2 } if node == children[0]
    ));
    assert_eq!(
        events.last(),
        Some(&TextEvent::Exit {
            node: root,
            nesting_level: 0,
        })
    );
}

#[test]
fn subtree_projection_uses_the_subtree_as_depth_zero() {
    let document = document();
    let paragraph = document.children(document.root())[0];
    let mut events = document.text_events_from(paragraph, classify);

    assert_eq!(
        events.next(),
        Some(TextEvent::Enter {
            node: paragraph,
            nesting_level: 0,
        })
    );
}

#[test]
fn projection_is_lazy_and_fused() {
    let document = document();
    let projection = count_classifications;
    CLASSIFICATIONS.store(0, Ordering::Relaxed);
    let mut events = document.text_events(projection);

    assert_eq!(CLASSIFICATIONS.load(Ordering::Relaxed), 1);
    assert!(matches!(events.next(), Some(TextEvent::Enter { .. })));
    assert_eq!(CLASSIFICATIONS.load(Ordering::Relaxed), 1);
    assert!(matches!(events.next(), Some(TextEvent::Enter { .. })));
    assert_eq!(CLASSIFICATIONS.load(Ordering::Relaxed), 2);

    while events.next().is_some() {}
    assert_eq!(events.next(), None);
    assert_eq!(events.next(), None);
}
