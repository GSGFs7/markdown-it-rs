#[cfg(feature = "sourcemap")]
use super::cleanup::fragments_join_children;
use super::cleanup::{EmphasisCleanup, needs_cleanup};
#[cfg(feature = "sourcemap")]
use super::scan::{materialize_delimiters, update_pair_sourcemaps};
#[cfg(feature = "sourcemap")]
use super::stack::PendingDelimiter;
use super::*;
use crate::MarkdownIt;
#[cfg(feature = "sourcemap")]
use crate::document::NodeChildren;
use crate::document::{Document, NodeId, Text};
use crate::parser::core::{CoreRule, CoreState};
use crate::parser::inline::InlineParserRule;
use crate::presets::Preset;

#[derive(Debug)]
struct CustomEmphasis;

struct CustomRenderer;
impl crate::render::NodeRenderer<CustomEmphasis> for CustomRenderer {
    fn render(
        &self,
        node: &crate::document::Node,
        _: &CustomEmphasis,
        ctx: &mut crate::render::RenderContext<'_>,
        out: &mut crate::render::Writer,
    ) {
        out.write_str("<x>");
        ctx.render_children(node.id(), out);
        out.write_str("</x>");
    }
}

fn run(input: &str, output: &str) {
    let md = &mut MarkdownIt::with_preset(Preset::CommonMark);
    let node = md.parse(input);

    #[cfg(feature = "sourcemap")]
    for event in node.events(node.root()) {
        assert!(event.node().srcmap().is_some());
    }
    assert_eq!(md.render_document(&node, "html"), output);
}

/// Parse with only CommonMark paragraph and emphasis rules.
fn run_minimal(input: &str, output: &str) {
    let md = &mut MarkdownIt::empty();
    crate::plugins::cmark::block::paragraph::add(md);
    crate::plugins::cmark::inline::emphasis::add(md);

    let node = md.parse(input);
    #[cfg(feature = "sourcemap")]
    for event in node.events(node.root()) {
        assert!(event.node().srcmap().is_some());
    }
    assert_eq!(
        md.render_document(&node, "html"),
        output,
        "parser for {input:?}"
    );
}

#[test]
fn cleanup_preflight_detects_empty_and_adjacent_text_nodes() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let root = document.root();
    let text = document.create_node(Text::new("a"));
    let other_text = document.create_node(Text::new("b"));
    let empty = document.create_node(Text::new(""));
    let other = document.create_node(());

    for (children, expected) in [
        (vec![], false),
        (vec![text], false),
        (vec![other], false),
        (vec![text, other, other_text], false),
        (vec![text, other_text], true),
        (vec![empty], true),
        (vec![other, empty], true),
    ] {
        document.take_children(root);
        document.attach_children(root, children);
        assert_eq!(needs_cleanup(&document, root), expected);
    }
}

#[test]
fn literal_closers_stay_text_before_later_emphasis() {
    let md = MarkdownIt::with_preset(Preset::CommonMark);
    let source = "a_ ".repeat(10_000) + "**雪**";
    let document = md.parse(&source);
    let paragraph = document.children(document.root())[0];
    let children = document.children(paragraph);
    assert_eq!(children.len(), 2);
    assert_eq!(
        document.node(children[0]).cast::<Text>().unwrap().as_str(),
        "a_ ".repeat(10_000)
    );
    #[cfg(feature = "sourcemap")]
    assert_eq!(
        document
            .node(children[0])
            .srcmap()
            .unwrap()
            .get_byte_offsets(),
        (0, 30_000)
    );
    #[cfg(feature = "sourcemap")]
    assert_eq!(
        document
            .node(children[1])
            .srcmap()
            .unwrap()
            .get_byte_offsets(),
        (30_000, source.len())
    );
    assert_eq!(
        md.render_document(&document, "html"),
        "<p>".to_owned() + &"a_ ".repeat(10_000) + "<strong>雪</strong></p>\n"
    );
}

#[test]
fn literal_marker_runs_preserve_inline_boundaries() {
    for (source, expected) in [
        ("a_ *b*", "<p>a_ <em>b</em></p>\n"),
        ("_a_b_", "<p><em>a_b</em></p>\n"),
        ("a_b", "<p>a_b</p>\n"),
        ("a_ &amp; b_", "<p>a_ &amp; b_</p>\n"),
        ("a_ \\_ b_", "<p>a_ _ b_</p>\n"),
        ("a_  \nb_", "<p>a_<br />\nb_</p>\n"),
        ("a_ `b_` c_", "<p>a_ <code>b_</code> c_</p>\n"),
        (
            "[a_ **雪**](url)",
            "<p><a href=\"url\">a_ <strong>雪</strong></a></p>\n",
        ),
        ("*a_ b*", "<p><em>a_ b</em></p>\n"),
        (
            "*__[b_a_)___>_",
            "<p>*<strong>[b_a_)</strong><em>&gt;</em></p>\n",
        ),
        (
            "_`__a*_[a_雪*雪*",
            "<p><em>`__a*</em>[a_雪<em>雪</em></p>\n",
        ),
    ] {
        run(source, expected);
    }
}

#[test]
fn cached_openers_bottom_is_rebased_after_matches_remove_nodes() {
    // A `*` match removes delimiters; the cached `_` bound must still allow the
    // trailing `_b_` to match.
    for (source, expected) in [
        (" *a_(c_*_b_)9", "<p><em>a_(c_</em><em>b</em>)9</p>\n"),
        (
            " *)😀é\n90é(c_*_b_)9",
            "<p><em>)😀é\n90é(c_</em><em>b</em>)9</p>\n",
        ),
        (
            " *)😀é\r90é(c_*_b_)9!!(< foo -->\n\n    <!-- fo",
            "<p><em>)😀é\n90é(c_</em><em>b</em>)9!!(&lt; foo --&gt;</p>\n<pre><code>&lt;!-- fo\n</code></pre>\n",
        ),
        (
            "> *a_(c_*_b_)9",
            "<blockquote>\n<p><em>a_(c_</em><em>b</em>)9</p>\n</blockquote>\n",
        ),
    ] {
        run(source, expected);
    }
}

#[test]
fn failed_closer_at_cached_bound_can_open_later_emphasis() {
    // A failed closer may still open a later pair; the bound is inclusive.
    run("a*b*c", "<p>a<em>b</em>c</p>\n");
}

#[test]
#[cfg(feature = "sourcemap")]
fn joining_text_preserves_first_node_metadata_and_source_maps() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let first = document.create_node(Text::new("🦀🦀"));
    document
        .node_mut(first)
        .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(0, 8)));
    document
        .node_mut(first)
        .attrs_mut()
        .push(("class".into(), "kept".into()));
    document.node_mut(first).ext_mut().insert(42_u8);
    let empty = document.create_node(Text::new(""));
    let second = document.create_node(Text::new("雪"));
    document
        .node_mut(second)
        .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(8, 11)));
    let third = document.create_node(Text::new("_"));
    document
        .node_mut(third)
        .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(11, 12)));
    let barrier = document.create_node(CustomEmphasis);
    let trailing = document.create_node(Text::new("🦀"));
    let mut nodes = vec![first, empty, second, third, barrier, trailing];

    fragments_join_children(&mut document, &mut nodes);

    assert_eq!(nodes, vec![first, barrier, trailing]);
    assert_eq!(
        document.node(first).cast::<Text>().unwrap().as_str(),
        "🦀🦀雪_"
    );
    assert_eq!(
        document.node(first).srcmap().unwrap().get_byte_offsets(),
        (0, 12)
    );
    assert_eq!(document.node(first).attrs()[0].1, "kept");
    assert_eq!(document.node(first).ext().get::<u8>(), Some(&42));
    assert_eq!(
        document.node(trailing).cast::<Text>().unwrap().as_str(),
        "🦀"
    );
    assert!(document.node(trailing).srcmap().is_none());
    for removed in [empty, second, third] {
        assert!(document.get_node(removed).is_none());
    }
}

#[test]
#[cfg(feature = "sourcemap")]
fn materializing_delimiters_merges_text_and_keeps_missing_source_maps() {
    use crate::common::sourcemap::SourcePos;

    let mut document = Document::new("", crate::document::Root::new(""));
    let prefix = document.create_node(Text::new("a"));
    let suffix = document.create_node(Text::new("b"));
    document
        .node_mut(suffix)
        .set_srcmap(Some(SourcePos::new(2, 3)));
    let barrier = document.create_node(CustomEmphasis);

    let mut nodes = NodeChildren::from_vec(vec![prefix, suffix, barrier]);
    let delims = [
        PendingDelimiter {
            node_pos: 1,
            marker: '_',
            length: 2,
            remaining: 1,
            open: false,
            close: true,
            srcmap: Some(SourcePos::new(1, 2)),
        },
        PendingDelimiter {
            node_pos: 3,
            marker: '🦀',
            length: 1,
            remaining: 1,
            open: true,
            close: false,
            srcmap: None,
        },
    ];

    materialize_delimiters(&mut document, &mut nodes, 0, &delims);

    assert_eq!(nodes.len(), 3);
    assert_eq!(nodes[0], prefix);
    assert_eq!(nodes[1], barrier);
    assert_eq!(document.text(prefix), Some("a_b"));
    assert!(document.node(prefix).srcmap().is_none());
    assert_eq!(document.text(nodes[2]), Some("🦀"));
    assert!(document.node(nodes[2]).srcmap().is_none());
    assert!(document.get_node(suffix).is_none());
}

#[test]
fn cmark_delimiter_cases_with_minimal_registration() {
    let cases: [(&str, &str); 11] = [
        ("*foo*", "<p><em>foo</em></p>\n"),
        ("**foo**", "<p><strong>foo</strong></p>\n"),
        ("***foo***", "<p><em><strong>foo</strong></em></p>\n"),
        ("_foo_bar_baz_", "<p><em>foo_bar_baz</em></p>\n"),
        ("foo *_*", "<p>foo <em>_</em></p>\n"),
        ("*foo**bar*", "<p><em>foo**bar</em></p>\n"),
        ("*foo _bar* baz_", "<p><em>foo _bar</em> baz_</p>\n"),
        (
            "***foo** bar*",
            "<p><em><strong>foo</strong> bar</em></p>\n",
        ),
        (
            "****foo****",
            "<p><strong><strong>foo</strong></strong></p>\n",
        ),
        ("unmatched * marker", "<p>unmatched * marker</p>\n"),
        ("雪 **强调** 雨", "<p>雪 <strong>强调</strong> 雨</p>\n"),
    ];

    for (input, expected) in cases {
        run_minimal(input, expected);
    }
}

#[test]
fn intraword_underscores_inside_emph() {
    run("_foo_bar_baz_", "<p><em>foo_bar_baz</em></p>\n");
}

#[test]
fn lone_underscore_inside_emph() {
    run("foo *_*", "<p>foo <em>_</em></p>\n");
}

#[test]
fn crossed_delimiters_leave_marker_inside_emph() {
    run("*foo _bar* baz_", "<p><em>foo _bar</em> baz_</p>\n");
}

#[test]
#[cfg(feature = "sourcemap")]
fn unicode_marker_uses_byte_offsets_for_source_maps() {
    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::block::paragraph::add(&mut md);

    md.add_renderer::<CustomEmphasis, _>("html", CustomRenderer);
    add_with::<'🦀', 1, true>(&mut md, |document| document.create_node(CustomEmphasis));

    let root = md.parse("a 🦀雪🦀 b");

    assert_eq!(md.render_document(&root, "html"), "<p>a <x>雪</x> b</p>\n");

    let paragraph = root.children(root.root())[0];
    let wrapper = root.node(root.children(paragraph)[1]);
    assert_eq!(wrapper.srcmap().unwrap().get_byte_offsets(), (2, 13));
}

#[test]
fn repeated_unicode_marker_counts_chars_and_consumes_bytes() {
    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::block::paragraph::add(&mut md);

    md.add_renderer::<CustomEmphasis, _>("html", CustomRenderer);
    add_with::<'🦀', 2, true>(&mut md, |document| document.create_node(CustomEmphasis));

    let root = md.parse("🦀🦀雪🦀🦀");

    assert_eq!(md.render_document(&root, "html"), "<p><x>雪</x></p>\n");

    #[cfg(feature = "sourcemap")]
    {
        let paragraph = root.children(root.root())[0];
        let wrapper = root.node(root.children(paragraph)[0]);
        assert_eq!(wrapper.srcmap().unwrap().get_byte_offsets(), (0, 19));

        let text = root.node(wrapper.children()[0]);
        assert_eq!(text.srcmap().unwrap().get_byte_offsets(), (8, 11));
    }
}

#[cfg(feature = "sourcemap")]
#[test]
fn pair_source_maps_skip_invalid_hints() {
    use crate::common::sourcemap::SourcePos;

    let source = "***";
    let mut document = Document::new(source, crate::document::Root::new(source));
    let root = document.root();
    let pair = document.create_node(Text::new("x"));
    document.push_child(root, pair);

    // Too short for the marker bytes: leave all maps untouched instead of
    // underflowing the subtraction.
    let mut opener_map = Some(SourcePos::new(0, 1));
    let mut closer_map = Some(SourcePos::new(2, 3));
    update_pair_sourcemaps(&mut document, &mut opener_map, &mut closer_map, pair, 2);
    assert_eq!(opener_map.unwrap().get_byte_offsets(), (0, 1));
    assert_eq!(closer_map.unwrap().get_byte_offsets(), (2, 3));
    assert!(document.node(pair).srcmap().is_none());

    // Reversed hints are ignored instead of producing reversed ranges.
    opener_map = Some(SourcePos::new(2, 1));
    update_pair_sourcemaps(&mut document, &mut opener_map, &mut closer_map, pair, 0);
    assert_eq!(opener_map.unwrap().get_byte_offsets(), (2, 1));

    // Well-formed hints are still updated as before.
    opener_map = Some(SourcePos::new(0, 2));
    closer_map = Some(SourcePos::new(1, 3));
    update_pair_sourcemaps(&mut document, &mut opener_map, &mut closer_map, pair, 1);
    assert_eq!(opener_map.unwrap().get_byte_offsets(), (0, 1));
    assert_eq!(closer_map.unwrap().get_byte_offsets(), (2, 3));
    assert_eq!(
        document.node(pair).srcmap().unwrap().get_byte_offsets(),
        (1, 2)
    );
}

#[test]
fn dirty_parent_tracking_covers_empty_text_edits_and_parent_links() {
    use crate::document::edit::EditBatch;

    let md = MarkdownIt::with_preset(Preset::CommonMark);

    // Exercise every mutation source before running EmphasisCleanup directly.
    let mut doc = Document::new("", crate::document::Root::new(""));
    doc.start_cleanup_tracking();
    let root = doc.root();

    // 1. Clean container with metadata-only edits on a detached Text stays clean.
    let clean_parent = doc.create_node(CustomEmphasis);
    let clean_child = doc.create_node(Text::new("untouched"));
    doc.node_mut(clean_child)
        .attrs_mut()
        .push(("data-k".into(), "v".into()));
    #[cfg(feature = "sourcemap")]
    doc.node_mut(clean_child)
        .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(0, 9)));
    doc.push_child(clean_parent, clean_child);
    doc.push_child(root, clean_parent);
    assert!(!doc.has_dirty_cleanup_parents());

    // 2. Empty Text and adjacent Text merge.
    let p_fragments = doc.create_node(CustomEmphasis);
    let t_prefix = doc.create_node(Text::new("a"));
    let t_empty = doc.create_node(Text::new(""));
    let t_middle = doc.create_node(Text::new("_"));
    let t_suffix = doc.create_node(Text::new("b"));
    let barrier = doc.create_node(CustomEmphasis);
    let t_standalone = doc.create_node(Text::new("*"));
    doc.attach_children(
        p_fragments,
        vec![t_prefix, t_empty, t_middle, t_suffix, barrier, t_standalone],
    );
    doc.push_child(root, p_fragments);

    // 3. Attached non-empty Text cleared via set_content / EditBatch.
    let p_edited = doc.create_node(CustomEmphasis);
    let t_cleared = doc.create_node(Text::new("will clear"));
    let t_kept = doc.create_node(Text::new("kept"));
    doc.push_child(p_edited, t_cleared);
    doc.push_child(root, p_edited);
    doc.value_mut::<Text>(t_cleared).unwrap().set_content("");
    doc.insert_after(t_cleared, t_kept);

    let p_batch = doc.create_node(CustomEmphasis);
    let t_batch = doc.create_node(Text::new("x"));
    doc.push_child(p_batch, t_batch);
    doc.push_child(root, p_batch);
    let mut batch = EditBatch::new();
    batch.replace_text(t_batch, 0..1, "");
    batch.commit(&mut doc);

    // 4. Removing a middle separator exposes two adjacent Text siblings.
    let p_removed_mid = doc.create_node(CustomEmphasis);
    let t_left = doc.create_node(Text::new("left-"));
    let mid = doc.create_node(CustomEmphasis);
    let t_right = doc.create_node(Text::new("right"));
    doc.attach_children(p_removed_mid, vec![t_left, mid, t_right]);
    doc.push_child(root, p_removed_mid);
    doc.remove_node(mid);

    // 5. Stale dirty parent deleted before cleanup runs must not panic.
    let p_deleted = doc.create_node(CustomEmphasis);
    let t_deleted = doc.create_node(Text::new(""));
    doc.push_child(p_deleted, t_deleted);
    doc.push_child(root, p_deleted);
    doc.remove_node(p_deleted);

    let mut state = CoreState::new("", &md, &mut doc);
    EmphasisCleanup.run(&mut state);

    assert!(!doc.has_dirty_cleanup_parents());
    assert_eq!(doc.children(clean_parent), &[clean_child]);
    assert_eq!(doc.parent(clean_child), Some(clean_parent));

    assert_eq!(
        doc.children(p_fragments),
        &[t_prefix, barrier, t_standalone]
    );
    assert_eq!(doc.text(t_prefix), Some("a_b"));
    assert_eq!(doc.text(t_standalone), Some("*"));
    for &alive in &[t_prefix, barrier, t_standalone] {
        assert_eq!(doc.parent(alive), Some(p_fragments));
    }
    for dead in [t_empty, t_middle, t_suffix] {
        assert!(doc.get_node(dead).is_none());
    }

    assert_eq!(doc.children(p_edited), &[t_kept]);
    assert_eq!(doc.parent(t_kept), Some(p_edited));
    assert!(doc.get_node(t_cleared).is_none());

    assert!(doc.children(p_batch).is_empty());
    assert!(doc.get_node(t_batch).is_none());

    assert_eq!(doc.children(p_removed_mid), &[t_left]);
    assert_eq!(doc.text(t_left), Some("left-right"));
    assert_eq!(doc.parent(t_left), Some(p_removed_mid));
    assert!(doc.get_node(t_right).is_none());
}

#[test]
fn plugin_created_text_fragments_are_cleaned_without_touching_detached_subtrees() {
    struct InsertFragments;

    impl CoreRule for InsertFragments {
        fn run(&self, state: &mut CoreState<'_>) {
            let doc = &mut *state.document;
            let attached = doc.create_node(CustomEmphasis);
            let a = doc.create_node(Text::new("*"));
            let b = doc.create_node(Text::new("!"));
            doc.push_child(attached, a);
            doc.push_child(attached, b);
            doc.push_child(doc.root(), attached);

            let replaced = doc.create_node(CustomEmphasis);
            let replaced_empty = doc.create_node(());
            let kept = doc.create_node(Text::new("*"));
            let mut batch = crate::document::edit::EditBatch::new();
            batch.replace_value(replaced_empty, Text::new(""));
            batch.commit(doc);
            doc.push_child(replaced, replaced_empty);
            doc.push_child(replaced, kept);
            doc.push_child(doc.root(), replaced);

            let detached = doc.create_node(CustomEmphasis);
            let nested = doc.create_node(CustomEmphasis);
            let empty = doc.create_node(Text::new(""));
            doc.push_child(detached, nested);
            doc.push_child(nested, empty);
            state.root_ext_mut().insert(empty);
        }
    }

    let mut md = MarkdownIt::with_preset(Preset::CommonMark);
    md.add_rule_instance(InsertFragments)
        .before::<EmphasisCleanup>();
    let doc = md.parse("");
    let children = doc.children(doc.root());
    assert_eq!(children.len(), 2);
    assert_eq!(doc.text(doc.children(children[0])[0]), Some("*!"));
    assert_eq!(doc.children(children[1]).len(), 1);
    assert_eq!(doc.text(doc.children(children[1])[0]), Some("*"));
    let root = doc.value::<crate::document::Root>(doc.root()).unwrap();
    let empty = *root.ext.get::<NodeId>().unwrap();
    assert_eq!(doc.text(empty), Some(""));
}

#[test]
fn cleanup_tracking_stops_when_the_rule_runs() {
    struct AddEmptyText;

    impl CoreRule for AddEmptyText {
        fn run(&self, state: &mut CoreState<'_>) {
            let doc = &mut *state.document;
            let child = doc.create_node(Text::new(""));
            doc.push_child(doc.root(), child);
        }
    }

    let mut md = MarkdownIt::with_preset(Preset::CommonMark);
    md.add_rule_instance(AddEmptyText)
        .after::<EmphasisCleanup>();
    let mut doc = md.parse("");
    let child = doc.children(doc.root())[0];
    assert_eq!(doc.text(child), Some(""));
    assert!(!doc.has_dirty_cleanup_parents());

    for _ in 0..32 {
        let parent = doc.create_node(CustomEmphasis);
        let child = doc.create_node(Text::new(""));
        doc.push_child(parent, child);
        doc.discard_node(parent);
    }
    assert!(!doc.has_dirty_cleanup_parents());

    let mut md = MarkdownIt::empty();
    md.add_rule_instance(AddEmptyText);
    let doc = md.parse("");
    assert!(!doc.has_dirty_cleanup_parents());
}

#[test]
fn cleanup_handles_a_document_replaced_by_a_core_rule() {
    struct ReplaceDocument;

    impl CoreRule for ReplaceDocument {
        fn run(&self, state: &mut CoreState<'_>) {
            let mut doc = Document::new("", crate::document::Root::new(""));
            let empty = doc.create_node(Text::new(""));
            doc.push_child(doc.root(), empty);
            *state.document = doc;
        }
    }

    let mut md = MarkdownIt::with_preset(Preset::CommonMark);
    md.add_rule_instance(ReplaceDocument)
        .after::<InlineParserRule>()
        .before::<EmphasisCleanup>();
    let doc = md.parse("");
    assert!(doc.children(doc.root()).is_empty());
}
