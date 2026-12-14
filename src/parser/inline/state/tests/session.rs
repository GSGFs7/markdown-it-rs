use super::*;

#[test]
fn finishing_nodes_preserves_source_and_byte_mapping() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![]);
    let mut state = InlineState {
        src: Cow::Owned("前x雪尾".to_owned()),
        pos_min: 0,
        pos: 7,
        pos_max: 7,
        md: &md,
        #[cfg(feature = "sourcemap")]
        mapping: Cow::Owned(vec![(0, 10)]),
        depth: 0,
        inline_ext: InlineRootExtSet::new(),
        scan_limit_cache: Cow::Owned(SharedScanSlot::default()),
        scan_hooks: Cow::Owned(OnceCell::new()),
        root_ext: None,
        links: LinkContext {
            link_level: 1,
            ..LinkContext::default()
        },
        suppression: ProbeSuppression::default(),
        ruleset: &ruleset,
        nodes: vec![document.create_node(Text::new("x"))].into(),
        delimiters: crate::parser::inline::helpers::emph_pair::PendingDelimiters::new(),
        document: &mut document,
        pending_text: Some((4, 7)),
    };

    state.flush_text();

    assert_eq!(state.src, "前x雪尾");
    #[cfg(feature = "sourcemap")]
    assert_eq!(state.mapping.as_ref(), &[(0, 10)]);
    assert_eq!(
        (state.pos, state.pos_max, state.links.link_level),
        (7, 7, 1)
    );
    assert_eq!(state.nodes.len(), 2);
    assert_eq!(
        state
            .document
            .node(state.nodes[1])
            .cast::<Text>()
            .unwrap()
            .as_str(),
        "雪"
    );
    #[cfg(feature = "sourcemap")]
    assert_eq!(
        state.document.node(state.nodes[1]).srcmap(),
        Some(crate::common::sourcemap::SourcePos::new(14, 17))
    );
    assert!(state.inline_ext.get::<SessionScratch>().is_none());
}

#[test]
fn finish_callbacks_see_flushed_nodes_in_registration_order() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![]);
    let mut state = check_state(&mut document, &md, &ruleset, "plain");
    state.on_finish(|state| {
        let node = state.document.node(state.nodes()[0]);
        assert!(node.parent().is_none());
        assert_eq!(node.cast::<Text>().unwrap().as_str(), "plain");
        let root = state.document.root();
        state.document.node_mut(root).ext_mut().insert(vec![1u8]);
    });
    state.on_finish(|state| {
        let root = state.document.root();
        state
            .document
            .node_mut(root)
            .ext_mut()
            .get_mut::<Vec<u8>>()
            .unwrap()
            .push(2);
    });
    state.tokenize();
    let nodes = state.finish();
    assert_eq!(nodes.len(), 1);
    assert_eq!(
        document
            .node(document.root())
            .ext()
            .get::<Vec<u8>>()
            .unwrap(),
        &[1, 2]
    );
}

#[test]
fn finish_callbacks_are_local_to_sessions_and_skipped_by_boundary_scans() {
    fn record(state: &mut InlineState<'_>) {
        let root = state.document.root();
        let depth = state.depth;
        state
            .document
            .node_mut(root)
            .ext_mut()
            .get_or_insert_default::<Vec<u32>>()
            .push(depth);
    }
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![]);
    let mut state = check_state(&mut document, &md, &ruleset, "plain");
    state.on_finish(record);
    {
        let mut boundary = scan(&mut state, 0..5).unwrap();
        boundary.on_finish(|_| panic!("boundary scans must not finish"));
        while boundary.skip_token().is_some() {}
    }
    state
        .parse_child_at(0..5, 1, LinkContext::default(), |child| {
            child.on_finish(record);
        })
        .unwrap();
    state.tokenize();
    state.finish();
    assert_eq!(
        document
            .node(document.root())
            .ext()
            .get::<Vec<u32>>()
            .unwrap(),
        &[1, 0]
    );
}

#[test]
fn source_extensions_are_shared_by_children_but_isolated_between_inputs() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![]);
    let mut state = check_state(&mut document, &md, &ruleset, "plain");
    state.shared_ext().insert(41u8);
    {
        let child = scan(&mut state, 0..5).unwrap();
        assert_eq!(child.shared_ext().get::<u8>(), Some(&41));
        child.shared_ext().insert(42u8);
    }
    assert_eq!(state.shared_ext().get::<u8>(), Some(&42));
    drop(state);
    let other = check_state(&mut document, &md, &ruleset, "plain");
    assert!(other.shared_ext().get::<u8>().is_none());
}

#[test]
fn top_level_plain_text_finishes_without_temporary_markers() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![]);
    let nodes = InlineState::parse(
        &mut document,
        " plain ".to_owned(),
        test_mapping(&[(0, 0)]),
        &md,
        &ruleset,
        None,
    );
    assert_eq!(nodes.len(), 1);
    assert_eq!(
        document.node(nodes[0]).cast::<Text>().unwrap().as_str(),
        "plain"
    );
    #[cfg(feature = "sourcemap")]
    assert_eq!(
        document.node(nodes[0]).srcmap(),
        Some(crate::common::sourcemap::SourcePos::new(1, 6))
    );
}

#[test]
fn subrange_preserves_parent_whitespace_and_multiline_mapping() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![]);
    let mut state = parent_state(&mut document, &md, &ruleset);
    let nodes = state.parse_subrange(1..10).unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(
        state
            .document
            .node(nodes[0])
            .cast::<Text>()
            .unwrap()
            .as_str(),
        " 雪\n次 "
    );
    #[cfg(feature = "sourcemap")]
    assert_eq!(
        state.document.node(nodes[0]).srcmap(),
        Some(crate::common::sourcemap::SourcePos::new(14, 34))
    );
    assert_eq!(state.src, "前{ 雪\n次 }尾");
    #[cfg(feature = "sourcemap")]
    assert_eq!(state.mapping.as_ref(), &[(0, 10), (9, 30)]);
    assert_eq!(
        (
            state.pos,
            state.pos_max,
            state.depth,
            state.links.link_level
        ),
        (3, 14, 0, 2)
    );
    assert_eq!(state.pending_text, Some((0, 3)));
    assert_eq!(state.nodes.len(), 1);
    assert_eq!(
        state
            .document
            .node(state.nodes[0])
            .cast::<Text>()
            .unwrap()
            .as_str(),
        "sentinel"
    );
    assert_eq!(state.inline_ext.get::<SessionScratch>().unwrap().0, 41);
}

#[test]
fn subrange_validates_ranges_and_empty_output() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![]);
    let mut state = parent_state(&mut document, &md, &ruleset);
    for range in [0..0, 11..11] {
        assert!(state.parse_subrange(range).unwrap().is_empty());
    }
    let reversed = Range { start: 2, end: 1 };
    for range in [reversed, 0..12, 0..usize::MAX, 3..4, 3..3] {
        assert!(state.parse_subrange(range).is_none());
    }
    assert_eq!(state.pending_text, Some((0, 3)));
    assert_eq!(state.inline_ext.get::<SessionScratch>().unwrap().0, 41);
}

#[test]
fn subrange_at_nesting_limit_emits_literal_text() {
    let mut document = Document::new(crate::document::Root::new());
    let mut md = MarkdownIt::empty();
    md.max_nesting = 1;
    let ruleset = RuleSet::new(vec![run_rule(|_| panic!("nesting limit must skip rules"))]);
    let mut state = parent_state(&mut document, &md, &ruleset);
    let nodes = state.parse_subrange(0..11).unwrap();
    assert_eq!(
        state
            .document
            .node(nodes[0])
            .cast::<Text>()
            .unwrap()
            .as_str(),
        "{ 雪\n次 }"
    );
}

#[cfg(feature = "sourcemap")]
#[test]
fn get_map_treats_malformed_mappings_as_missing() {
    let md = MarkdownIt::empty();
    let ruleset = md.inline.rules();
    let source = " abcdefgh";
    for (mapping, expected) in [
        (vec![], None),
        (vec![(1, 0)], None),
        (vec![(0, 0), (2, 2), (1, 1)], None),
        (vec![(0, 4), (2, 0)], None),
        (vec![(0, usize::MAX)], None),
        (vec![(0, 0), (2, 4)], Some((1, 6))),
    ] {
        let mut document = Document::with_source_len(source.len(), crate::document::Root::new());
        let nodes = InlineState::parse(&mut document, " abc".into(), mapping, &md, ruleset, None);
        let [text] = nodes.as_slice() else {
            panic!("expected one text node");
        };
        assert_eq!(document.text(*text), Some("abc"));
        assert_eq!(
            document
                .node(*text)
                .srcmap()
                .map(|map| map.get_byte_offsets()),
            expected
        );
    }
}

#[test]
fn before_and_prev_char_are_scoped_to_the_active_inline_window() {
    use crate::parser::inline::InlineRule;

    #[derive(Debug, Default)]
    struct Seen(Vec<(String, Option<char>)>);

    struct RecordAt;
    impl InlineRule for RecordAt {
        const MARKER: char = '@';

        fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
            state
                .shared_ext()
                .get_or_insert_default::<Seen>()
                .0
                .push((state.before().to_owned(), state.prev_char()));
            None
        }
    }

    struct SubrangeBracket;
    impl InlineRule for SubrangeBracket {
        const MARKER: char = '[';

        fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
            let end = state.remaining().find(']')?;
            let children = state.parse_subrange(1..end)?;
            let node = state.document.create_node(Text::new(""));
            for child in children {
                state.document.push_child(node, child);
            }
            Some((Some(node), end + 1))
        }
    }

    let mut md = MarkdownIt::empty();
    md.inline.add_rule::<SubrangeBracket>();
    md.inline.add_rule::<RecordAt>();
    let ruleset = md.inline.rules();

    // Leading spaces are trimmed before parsing, so root `before()` starts empty.
    let mut document = Document::new(crate::document::Root::new());
    let mut root_state = InlineState::new(
        &mut document,
        "   @a雪@[@x@]",
        3,
        "   @a雪@[@x@]".len(),
        &md,
        ruleset,
        0,
        0,
    );
    root_state.tokenize();
    let seen = root_state.shared_ext().get::<Seen>().unwrap().0.clone();
    assert_eq!(
        seen,
        vec![
            (String::new(), None),
            ("@a雪".to_owned(), Some('雪')),
            (String::new(), None),
            ("@x".to_owned(), Some('x')),
        ]
    );
}

#[test]
fn parse_subrange_in_link_sets_in_link_and_suppresses_nested_links() {
    use crate::parser::inline::InlineRule;

    #[derive(Debug)]
    struct CustomLink;

    struct WikiLink;
    impl InlineRule for WikiLink {
        const MARKER: char = '{';

        fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
            if state.in_link() || !state.remaining().starts_with("{{") {
                return None;
            }
            let close = state.remaining()[2..].find("}}")?;
            let children = state.parse_subrange_in_link(2..2 + close)?;
            let node = state.document.create_node(CustomLink);
            for child in children {
                state.document.push_child(node, child);
            }
            Some((Some(node), close + 4))
        }
    }

    struct InnerLink;
    impl InlineRule for InnerLink {
        const MARKER: char = '(';

        fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
            if state.in_link() || !state.remaining().starts_with("((") {
                return None;
            }
            let close = state.remaining()[2..].find("))")?;
            let children = state.parse_subrange_in_link(2..2 + close)?;
            let node = state.document.create_node(CustomLink);
            for child in children {
                state.document.push_child(node, child);
            }
            Some((Some(node), close + 4))
        }
    }

    let mut md = MarkdownIt::new();
    md.inline.add_rule::<WikiLink>();
    md.inline.add_rule::<InnerLink>();
    md.add_renderer::<CustomLink, _>("html", crate::render::HtmlInlineElementRenderer("a"));

    // Nested `[no](/u)` and `((no))` are suppressed inside `{{...}}`, while
    // emphasis, images, and outer links after `{{...}}` still work.
    assert_eq!(
        md.render("{{*em* [no](/u) ((no)) ![alt](/i)}} ((ok)) [yes](/ok)"),
        "<p><a><em>em</em> [no](/u) ((no)) <img src=\"/i\" alt=\"alt\"></a> <a>ok</a> <a href=\"/ok\">yes</a></p>\n"
    );
}

#[test]
fn root_text_scan_preserves_trimmed_ranges_and_pending_prefixes() {
    use crate::parser::inline::{InlineMapping, InlineRule};

    struct CheckPrefix;
    impl InlineRule for CheckPrefix {
        const MARKER: char = '§';

        fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
            assert_eq!(state.before(), "雪");
            assert_eq!(state.trailing_text(), "雪");
            Some((None, '§'.len_utf8()))
        }
    }

    let mut md = MarkdownIt::new();
    md.inline.add_rule::<CheckPrefix>();
    let rules = md.inline.rules();
    assert!(rules.leading_text_scanner());
    for source in [" \t雪\t ", " \t雪§\t "] {
        let mut document = Document::new(crate::document::Root::new());
        #[cfg(feature = "sourcemap")]
        let mapping: InlineMapping = vec![(0, 10)];
        #[cfg(not(feature = "sourcemap"))]
        let mapping = InlineMapping;
        let nodes = InlineState::parse(&mut document, source.into(), mapping, &md, rules, None);
        let &[text] = nodes.as_slice() else {
            panic!("expected one text node");
        };
        assert_eq!(document.text(text), Some("雪"));
        #[cfg(feature = "sourcemap")]
        assert_eq!(
            document.node(text).srcmap().unwrap().get_byte_offsets(),
            (12, 15)
        );
    }
}
