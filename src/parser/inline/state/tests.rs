use std::sync::{Arc, Mutex};

use super::*;
use crate::links::LinkFormatter;
use crate::parser::inline::{
    InlineCheckFn,
    InlineCheckRunner,
    InlineRule,
    InlineRuleFns,
    InlineRunFn,
    InlineRunRunner,
};

impl<'a> InlineState<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        document: &'a mut Document,
        source: &'a str,
        start: usize,
        end: usize,
        md: &'a MarkdownIt,
        ruleset: &'a RuleSet,
        depth: u32,
        link_level: i32,
    ) -> Self {
        #[cfg(debug_assertions)]
        super::super::validation::inline_range(source, start, end);
        Self {
            src: Cow::Borrowed(source),
            pos: start,
            pos_max: end,
            md,
            #[cfg(feature = "sourcemap")]
            mapping: Cow::Borrowed(&[(0, 0)]),
            depth,
            inline_ext: InlineRootExtSet::new(),
            scan_limit_cache: Cow::Owned(SharedScanSlot::default()),
            scan_hooks: Cow::Owned(OnceCell::new()),
            root_ext: None,
            link_level,
            markdown_link_depth: 0,
            html_link_depth: 0,
            suppress_bracket_links: false,
            suppress_inline_containers: false,
            ruleset,
            nodes: NodeChildren::new(),
            delimiters: super::super::helpers::emph_pair::PendingDelimiters::new(),
            document,
            pending_text: None,
        }
    }
}

// Test shorthand for a nested boundary scan; production uses child_state directly.
fn scan<'s>(state: &'s mut InlineState<'_>, range: Range<usize>) -> Option<InlineState<'s>> {
    state.child_state(range)
}

fn check_rule(check: InlineCheckFn) -> InlineRuleFns {
    InlineRuleFns {
        run: InlineRunRunner::Static(panic_run),
        check: InlineCheckRunner::Static(check),
        marker: '\0',
        literal: false,
        pair_probe_reusable: false,
    }
}

fn run_rule_with_marker(run: InlineRunFn, marker: char) -> InlineRuleFns {
    InlineRuleFns {
        run: InlineRunRunner::Static(run),
        check: InlineCheckRunner::Static(panic_check),
        marker,
        literal: false,
        pair_probe_reusable: false,
    }
}

fn run_rule(run: InlineRunFn) -> InlineRuleFns {
    run_rule_with_marker(run, '\0')
}

fn panic_check(_: &mut InlineState<'_>) -> Option<usize> {
    unreachable!("rule check must not be called")
}

fn panic_run(_: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
    unreachable!("rule run must not be called")
}

#[derive(Debug, Default)]
struct SessionScratch(usize);

fn parent_state<'a>(
    document: &'a mut Document,
    md: &'a MarkdownIt,
    ruleset: &'a RuleSet,
) -> InlineState<'a> {
    let mut inline_ext = InlineRootExtSet::new();
    inline_ext.insert(SessionScratch(41));
    InlineState {
        src: Cow::Owned("前{ 雪\n次 }尾".to_owned()),
        pos: 3,
        pos_max: 14,
        md,
        #[cfg(feature = "sourcemap")]
        mapping: Cow::Owned(vec![(0, 10), (9, 30)]),
        depth: 0,
        inline_ext,
        scan_limit_cache: Cow::Owned(SharedScanSlot::default()),
        scan_hooks: Cow::Owned(OnceCell::new()),
        root_ext: None,
        link_level: 2,
        markdown_link_depth: 0,
        html_link_depth: 0,
        suppress_bracket_links: false,
        suppress_inline_containers: false,
        ruleset,
        nodes: vec![document.create_node(Text::new("sentinel"))].into(),
        delimiters: super::super::helpers::emph_pair::PendingDelimiters::new(),
        document,
        pending_text: Some((0, 3)),
    }
}

/// Inline state with a small source and no pending text, for check tests.
fn check_state<'a>(
    document: &'a mut Document,
    md: &'a MarkdownIt,
    ruleset: &'a RuleSet,
    source: &str,
) -> InlineState<'a> {
    InlineState {
        src: Cow::Owned(source.to_owned()),
        pos: 0,
        pos_max: source.len(),
        md,
        #[cfg(feature = "sourcemap")]
        mapping: Cow::Owned(vec![(0, 0)]),
        depth: 0,
        inline_ext: InlineRootExtSet::new(),
        scan_limit_cache: Cow::Owned(SharedScanSlot::default()),
        scan_hooks: Cow::Owned(OnceCell::new()),
        root_ext: None,
        link_level: 0,
        markdown_link_depth: 0,
        html_link_depth: 0,
        suppress_bracket_links: false,
        suppress_inline_containers: false,
        ruleset,
        nodes: NodeChildren::new(),
        delimiters: super::super::helpers::emph_pair::PendingDelimiters::new(),
        document,
        pending_text: None,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct CheckParentSnapshot {
    cursor: (usize, usize, u32, i32),
    pending_text: Option<(usize, usize)>,
    source: String,
    #[cfg(feature = "sourcemap")]
    mapping: crate::parser::inline::InlineMapping,
    inline_ext: String,
    root_ext: String,
    nodes: String,
}

fn check_parent_snapshot(state: &InlineState<'_>) -> CheckParentSnapshot {
    CheckParentSnapshot {
        cursor: (state.pos, state.pos_max, state.depth, state.link_level),
        pending_text: state.pending_text,
        source: state.src.to_string(),
        #[cfg(feature = "sourcemap")]
        mapping: state.mapping.to_vec(),
        inline_ext: format!("{:?}", state.inline_ext),
        root_ext: format!("{:?}", state.root_ext),
        nodes: state
            .nodes
            .iter()
            .map(|&id| format!("{:?}", state.document.events(id).collect::<Vec<_>>()))
            .collect(),
    }
}

#[test]
fn finishing_nodes_preserves_source_and_byte_mapping() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
    let mut state = InlineState {
        src: Cow::Owned("前x雪尾".to_owned()),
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
        link_level: 1,
        markdown_link_depth: 0,
        html_link_depth: 0,
        suppress_bracket_links: false,
        suppress_inline_containers: false,
        ruleset: &ruleset,
        nodes: vec![document.create_node(Text::new("x"))].into(),
        delimiters: super::super::helpers::emph_pair::PendingDelimiters::new(),
        document: &mut document,
        pending_text: Some((4, 7)),
    };

    state.flush_text();

    assert_eq!(state.src, "前x雪尾");
    #[cfg(feature = "sourcemap")]
    assert_eq!(state.mapping.as_ref(), &[(0, 10)]);
    assert_eq!((state.pos, state.pos_max, state.link_level), (7, 7, 1));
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
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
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
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "plain");
    state.on_finish(record);
    {
        let mut boundary = scan(&mut state, 0..5).unwrap();
        boundary.on_finish(|_| panic!("boundary scans must not finish"));
        while boundary.skip_token().is_some() {}
    }
    state
        .parse_child_at(0..5, 1, 0, |child| child.on_finish(record))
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
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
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
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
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
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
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
        (state.pos, state.pos_max, state.depth, state.link_level),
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
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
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
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    md.max_nesting = 1;
    let ruleset = RuleSet {
        runs: vec![run_rule(|_| panic!("nesting limit must skip rules"))],
        checks: vec![],
    };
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

#[test]
fn normal_parse_does_not_call_check() {
    let mut document = Document::new("", crate::document::Root::new(""));
    fn emit(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let content = state.remaining().to_owned();
        Some((
            Some(state.document.create_node(Text::new(content))),
            state.remaining().len(),
        ))
    }
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![run_rule(emit)],
        checks: vec![check_rule(|_| panic!("normal parsing must not call check"))],
    };
    let nodes = InlineState::parse(
        &mut document,
        "x".to_owned(),
        test_mapping(&[(0, 0)]),
        &md,
        &ruleset,
        None,
    );
    assert_eq!(nodes.len(), 1);
    assert_eq!(
        document.node(nodes[0]).cast::<Text>().unwrap().as_str(),
        "x"
    );
}

#[test]
fn run_dispatch_skips_non_matching_markers() {
    let mut document = Document::new("", crate::document::Root::new(""));
    fn panic_run_with(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        panic!(
            "rule for another marker must not run on {:?}",
            state.remaining()
        )
    }
    fn consume_all(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let content = state.remaining().to_owned();
        Some((
            Some(state.document.create_node(Text::new(content))),
            state.remaining().len(),
        ))
    }

    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![
            run_rule_with_marker(panic_run_with, '!'),
            run_rule(consume_all),
        ],
        checks: vec![],
    };

    for source in ["abc", "雪x"] {
        let nodes = InlineState::parse(
            &mut document,
            source.to_owned(),
            test_mapping(&[(0, 0)]),
            &md,
            &ruleset,
            None,
        );
        assert_eq!(nodes.len(), 1);
        assert_eq!(
            document.node(nodes[0]).cast::<Text>().unwrap().as_str(),
            source
        );
    }
}

#[test]
fn run_dispatch_matches_unicode_marker() {
    let mut document = Document::new("", crate::document::Root::new(""));
    fn consume_snow(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        assert!(state.remaining().starts_with('雪'));
        Some((
            Some(state.document.create_node(Text::new("雪"))),
            '雪'.len_utf8(),
        ))
    }
    fn consume_all(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let content = state.remaining().to_owned();
        Some((
            Some(state.document.create_node(Text::new(content))),
            state.remaining().len(),
        ))
    }

    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![
            run_rule_with_marker(consume_snow, '雪'),
            run_rule(consume_all),
        ],
        checks: vec![],
    };
    let nodes = InlineState::parse(
        &mut document,
        "雪x".to_owned(),
        test_mapping(&[(0, 0)]),
        &md,
        &ruleset,
        None,
    );
    assert_eq!(nodes.len(), 2);
    assert_eq!(
        document.node(nodes[0]).cast::<Text>().unwrap().as_str(),
        "雪"
    );
    assert_eq!(
        document.node(nodes[1]).cast::<Text>().unwrap().as_str(),
        "x"
    );

    let nodes = InlineState::parse(
        &mut document,
        "xx".to_owned(),
        test_mapping(&[(0, 0)]),
        &md,
        &ruleset,
        None,
    );
    assert_eq!(nodes.len(), 1);
    assert_eq!(
        document.node(nodes[0]).cast::<Text>().unwrap().as_str(),
        "xx"
    );
}

#[test]
fn run_dispatch_preserves_wildcard_order() {
    let mut document = Document::new("", crate::document::Root::new(""));
    fn consume_x(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if !state.remaining().starts_with('x') {
            return None;
        }
        Some((Some(state.document.create_node(Text::new("X"))), 1))
    }
    fn consume_all(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let content = state.remaining().to_owned();
        Some((
            Some(state.document.create_node(Text::new(content))),
            state.remaining().len(),
        ))
    }
    fn panic_run(_: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        panic!("later rule must not run after an earlier wildcard match")
    }

    let md = MarkdownIt::empty();
    // The marker rule is registered first and must win over the wildcard.
    let marker_first = RuleSet {
        runs: vec![run_rule_with_marker(consume_x, 'x'), run_rule(consume_all)],
        checks: vec![],
    };
    let nodes = InlineState::parse(
        &mut document,
        "xy".to_owned(),
        test_mapping(&[(0, 0)]),
        &md,
        &marker_first,
        None,
    );
    assert_eq!(nodes.len(), 2);
    assert_eq!(
        document.node(nodes[0]).cast::<Text>().unwrap().as_str(),
        "X"
    );
    assert_eq!(
        document.node(nodes[1]).cast::<Text>().unwrap().as_str(),
        "y"
    );

    // A wildcard registered first must keep its position and win.
    let wildcard_first = RuleSet {
        runs: vec![run_rule(consume_all), run_rule_with_marker(panic_run, 'x')],
        checks: vec![],
    };
    let nodes = InlineState::parse(
        &mut document,
        "xy".to_owned(),
        test_mapping(&[(0, 0)]),
        &md,
        &wildcard_first,
        None,
    );
    assert_eq!(nodes.len(), 1);
    assert_eq!(
        document.node(nodes[0]).cast::<Text>().unwrap().as_str(),
        "xy"
    );
}

#[test]
fn check_advances_pending_text_between_tokens() {
    let mut document = Document::new("", crate::document::Root::new(""));
    fn check_sequence(context: &mut InlineState<'_>) -> Option<usize> {
        let remaining = context.remaining();
        if remaining.starts_with('a') {
            None
        } else if remaining.starts_with('b') {
            assert_eq!(context.trailing_text(), "a");
            Some(1)
        } else if remaining.starts_with('c') {
            assert_eq!(context.trailing_text(), "");
            context.push_text(context.pos, context.pos + 1);
            Some(1)
        } else {
            None
        }
    }
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(check_sequence)],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "abc");
    let mut context = scan(&mut state, 0..3).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token(), None);
    assert_eq!(context.trailing_text(), "c");

    assert_eq!(state.pending_text, None);
    assert_eq!((state.pos, state.pos_max, state.link_level), (0, 3, 0));
}

#[test]
fn check_stops_at_nesting_limit() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    md.max_nesting = 1;
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|_| panic!("nesting limit must skip checks"))],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "abc");
    let mut context = scan(&mut state, 0..3).unwrap();
    let mut deep = scan(&mut context, 0..3).unwrap();

    assert_eq!(deep.skip_token().unwrap(), 3);
    assert_eq!(deep.skip_token(), None);
}

#[test]
fn nesting_limit_decision_is_shared_with_shallower_scans() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    md.max_nesting = 1;
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|_| panic!("cached cutoff must skip checks"))],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "前abc");
    {
        let mut deep = state.child_state_at(3..6, 2, 0).unwrap();
        assert_eq!(deep.skip_token(), Some(3));
    }
    // A different start with the same end still observes the absolute cursor
    // recorded by the nested scan.
    let mut shallow = state.child_state_at(0..6, 0, 0).unwrap();
    shallow.pos = 3;
    assert_eq!(shallow.skip_token(), Some(3));
    assert_eq!(shallow.trailing_text(), "abc");
    assert_eq!(shallow.skip_token(), None);
}

#[test]
fn nesting_limit_decisions_are_isolated_by_range_end() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    md.max_nesting = 1;
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
    // Test both short-to-long and long-to-short reuse of the same source.
    for (truncated_end, other_end) in [(5, 7), (7, 5)] {
        let mut state = check_state(&mut document, &md, &ruleset, "前abcd");
        {
            let mut deep = state.child_state_at(3..truncated_end, 2, 0).unwrap();
            assert_eq!(deep.skip_token(), Some(truncated_end - 3));
        }
        let mut shallow = state.child_state_at(3..other_end, 0, 0).unwrap();
        assert_eq!(shallow.skip_token(), Some(1));
        assert_eq!(shallow.remaining().len(), other_end - 4);
    }
}

#[test]
fn check_no_match_falls_through_to_lower_priority_rules() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![
            InlineRuleFns {
                run: InlineRunRunner::Static(panic_run),
                check: InlineCheckRunner::Static(|_| None),
                marker: 'x',
                literal: false,
                pair_probe_reusable: false,
            },
            InlineRuleFns {
                run: InlineRunRunner::Static(panic_run),
                check: InlineCheckRunner::Static(|_| Some(1)),
                marker: 'x',
                literal: false,
                pair_probe_reusable: false,
            },
        ],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token(), None);
    assert_eq!(context.remaining(), "");
}

#[test]
fn check_dispatch_skips_non_matching_markers() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![InlineRuleFns {
            run: InlineRunRunner::Static(panic_run),
            check: InlineCheckRunner::Static(|_| panic!("marker must filter check dispatch")),
            marker: 'y',
            literal: false,
            pair_probe_reusable: false,
        }],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token(), None);
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid check length 0")]
fn check_rejects_zero_length() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|_| Some(0))],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();
    let _ = context.skip_token();
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid check length 2")]
fn check_rejects_out_of_bounds_length() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|_| Some(2))],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();
    let _ = context.skip_token();
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid check length 1")]
fn check_rejects_non_utf8_length() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|_| Some(1))],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "éx");
    let mut context = scan(&mut state, 0..3).unwrap();
    let _ = context.skip_token();
}

#[test]
fn child_state_validates_ranges_and_empty_output() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "éx");

    for range in [0..0, 0..2, 0..3] {
        assert!(scan(&mut state, range).is_some());
    }
    for range in [1..2, 0..4, Range { start: 2, end: 1 }] {
        assert!(scan(&mut state, range).is_none());
    }

    let mut empty = scan(&mut state, 0..0).unwrap();
    assert_eq!(empty.skip_token(), None);

    let mut full = scan(&mut state, 0..3).unwrap();
    assert_eq!(full.skip_token().unwrap(), 2);
    assert_eq!(full.skip_token().unwrap(), 1);
    assert_eq!(full.skip_token(), None);
}

#[test]
fn child_state_keeps_parent_state() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
    let mut state = parent_state(&mut document, &md, &ruleset);
    let before = check_parent_snapshot(&state);
    let mut context = scan(&mut state, 0..11).unwrap();

    assert_eq!(context.depth, 1);
    assert_eq!(context.link_level, 2);
    assert_eq!(context.remaining(), "{ 雪\n次 }");
    assert_eq!(context.markdown_it().max_nesting, md.max_nesting);
    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token().unwrap(), 1);

    assert_eq!(state.pending_text, Some((0, 3)));
    assert_eq!(
        (state.pos, state.pos_max, state.depth, state.link_level),
        (3, 14, 0, 2)
    );
    assert_eq!(state.nodes.len(), 1);
    assert_eq!(state.inline_ext.get::<SessionScratch>().unwrap().0, 41);
    assert_eq!(check_parent_snapshot(&state), before);
}

#[test]
fn check_matches_and_no_matches_keep_scratch_and_effects_private() {
    let mut document = Document::new("", crate::document::Root::new(""));
    fn check(context: &mut InlineState<'_>) -> Option<usize> {
        assert_eq!(context.root_ext.unwrap().get::<u16>(), Some(&73));
        context
            .inline_ext
            .get_or_insert_default::<SessionScratch>()
            .0 += 1;
        if context.remaining().starts_with('{') {
            {
                context.link_level = context
                    .link_level
                    .checked_add(1)
                    .expect("check link level overflow");
                Some(1)
            }
        } else {
            None
        }
    }

    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![run_rule(panic_run)],
        checks: vec![check_rule(check)],
    };
    let mut root_ext = RootExtSet::new();
    root_ext.insert(73u16);
    let mut state = parent_state(&mut document, &md, &ruleset);
    state.root_ext = Some(&root_ext);
    #[cfg(feature = "sourcemap")]
    state
        .document
        .node_mut(state.nodes[0])
        .set_srcmap(Some(crate::common::sourcemap::SourcePos::new(10, 13)));
    state
        .document
        .node_mut(state.nodes[0])
        .attrs_mut()
        .push(("sentinel".into(), "unchanged".into()));
    state
        .document
        .node_mut(state.nodes[0])
        .ext_mut()
        .insert(17u8);
    let child = state.document.create_node(Text::new("child"));
    state.document.push_child(state.nodes[0], child);
    let before = check_parent_snapshot(&state);

    // Invalid and empty ranges must leave the same populated parent untouched.
    assert!(scan(&mut state, 3..4).is_none()); // inside 雪's UTF-8 bytes
    assert!(scan(&mut state, 0..12).is_none());
    assert!(scan(&mut state, Range { start: 2, end: 1 }).is_none());
    assert!(scan(&mut state, 0..0).unwrap().skip_token().is_none());
    assert_eq!(check_parent_snapshot(&state), before);

    for session in 0..4 {
        let mut context = match session {
            0 => state
                .child_state_at(0..state.remaining().len(), state.depth, state.link_level)
                .expect("current source range is valid"),
            1 => state
                .child_state_at(0..state.remaining().len(), state.depth, state.link_level)
                .expect("scan offset is valid"),
            _ => scan(&mut state, 0..11).unwrap(),
        };
        assert!(context.inline_ext.is_empty());
        assert_eq!(context.skip_token().unwrap(), 1);
        assert_eq!(context.link_level, 3);
        assert_eq!(context.inline_ext.get::<SessionScratch>().unwrap().0, 1);

        let scan_end = context.remaining().len();
        let mut child = scan(&mut context, 0..scan_end).unwrap();
        assert!(child.inline_ext.is_empty());
        assert!(child.skip_token().is_some());
        assert_eq!(child.inline_ext.get::<SessionScratch>().unwrap().0, 1);
        assert_eq!(context.inline_ext.get::<SessionScratch>().unwrap().0, 1);

        while context.skip_token().is_some() {}
        assert_eq!(context.link_level, 3);
        assert!(context.inline_ext.get::<SessionScratch>().unwrap().0 > 1);
        assert_eq!(check_parent_snapshot(&state), before);
    }
}

#[test]
fn recursive_check_validates_ranges_and_empty_suffixes() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "éx");
    let mut context = scan(&mut state, 0..3).unwrap();

    assert!(scan(&mut context, Range { start: 2, end: 1 }).is_none());
    assert!(scan(&mut context, 0..4).is_none());
    assert!(scan(&mut context, 1..2).is_none());

    let mut empty = scan(&mut context, 0..0).unwrap();
    assert_eq!(empty.depth, 2);
    assert_eq!(empty.remaining(), "");
    assert_eq!(empty.trailing_text(), "");
    assert_eq!(empty.skip_token(), None);

    let mut full = scan(&mut context, 0..3).unwrap();
    assert_eq!(full.remaining(), "éx");
    assert_eq!(full.link_level, 0);
    assert_eq!(full.skip_token().unwrap(), 2);
    assert_eq!(full.skip_token().unwrap(), 1);
    assert_eq!(full.skip_token(), None);

    // A rule reporting no match does not poison later child sessions.
    let no_match = RuleSet {
        runs: vec![],
        checks: vec![InlineRuleFns {
            run: InlineRunRunner::Static(panic_run),
            check: InlineCheckRunner::Static(|_| None),
            marker: 'x',
            literal: false,
            pair_probe_reusable: false,
        }],
    };
    let mut state = check_state(&mut document, &md, &no_match, "x");
    let mut context = scan(&mut state, 0..1).unwrap();
    assert!(context.skip_token().is_some());
    assert_eq!(context.skip_token(), None);
    assert!(scan(&mut context, 0..0).is_some());
    assert!(scan(&mut context, 0..1).is_none());
}

#[test]
fn recursive_check_depth_limit_is_exact() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    md.max_nesting = 3;
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "xy");

    let mut first = scan(&mut state, 0..2).unwrap();
    assert_eq!(first.depth, 1);

    let mut second = scan(&mut first, 0..2).unwrap();
    assert_eq!(second.depth, 2);
    assert_eq!(second.remaining(), "xy");

    let mut limit = scan(&mut second, 0..2).unwrap();
    assert_eq!(limit.depth, 3);
    // At the limit checks still run; with no checks one byte is consumed.
    assert_eq!(limit.skip_token().unwrap(), 1);

    let mut over = scan(&mut limit, 0..1).unwrap();
    assert_eq!(over.depth, 4);
    assert_eq!(over.skip_token().unwrap(), 1);
    assert!(over.skip_token().is_none());
}

#[test]
fn recursive_check_relative_ranges_keep_child_state_isolated() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "abcdef");
    let mut parent = scan(&mut state, 0..6).unwrap();

    assert_eq!(parent.skip_token().unwrap(), 1);
    assert_eq!(parent.trailing_text(), "a");

    let mut child = scan(&mut parent, 1..3).unwrap();
    assert_eq!(child.remaining(), "cd");
    assert_eq!(child.trailing_text(), "");
    assert_eq!(child.skip_token().unwrap(), 1);
    assert_eq!(child.skip_token().unwrap(), 1);
    assert_eq!(child.trailing_text(), "cd");

    assert_eq!(parent.remaining(), "bcdef");
    assert_eq!(parent.trailing_text(), "a");
    assert_eq!(parent.link_level, 0);
    assert_eq!(state.pending_text, None);
    assert_eq!((state.pos, state.pos_max), (0, 6));
}

#[test]
fn recursive_check_inherits_current_link_level_and_isolates_effects() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    crate::plugins::html::html_inline::add(&mut md);
    let ruleset = md.inline.rules();
    let source = "<a><a>";
    let mut state = check_state(&mut document, &md, ruleset, source);
    let mut parent = scan(&mut state, 0..source.len()).unwrap();

    assert_eq!(parent.skip_token().unwrap(), 3);
    assert_eq!(parent.link_level, 1);

    let mut child = scan(&mut parent, 0..3).unwrap();
    assert_eq!(child.link_level, 1);
    assert_eq!(child.skip_token().unwrap(), 3);
    assert_eq!(child.link_level, 2);

    assert_eq!(parent.remaining(), "<a>");
    assert_eq!(parent.link_level, 1);
    assert_eq!(state.link_level, 0);
}

#[test]
fn recursive_check_child_scratch_is_private() {
    let mut document = Document::new("", crate::document::Root::new(""));
    use crate::parser::inline::helpers::code_pair::CodePairScanner;

    let mut md = MarkdownIt::empty();
    md.inline.add_rule::<CodePairScanner<'`'>>();
    let ruleset = md.inline.rules();
    let mut state = check_state(&mut document, &md, ruleset, "`x`");
    let mut parent = scan(&mut state, 0..3).unwrap();

    // An unclosed child scan must not poison its siblings.
    let mut short = scan(&mut parent, 0..2).unwrap();
    assert_eq!(short.skip_token().unwrap(), 1);
    assert_eq!(short.skip_token().unwrap(), (2) - (1));
    assert_eq!(short.skip_token(), None);

    let mut long = scan(&mut parent, 0..3).unwrap();
    assert_eq!(long.skip_token().unwrap(), 3);
    assert_eq!(long.skip_token(), None);

    let mut again = scan(&mut parent, 0..3).unwrap();
    assert_eq!(again.skip_token().unwrap(), 3);
    assert_eq!(again.skip_token(), None);
}

#[test]
fn recursive_check_same_range_terminates_at_depth_limit() {
    let mut document = Document::new("", crate::document::Root::new(""));
    use std::cell::Cell;

    thread_local! {
        static CALLS: Cell<usize> = const { Cell::new(0) };
    }

    fn same_range(context: &mut InlineState<'_>) -> Option<usize> {
        CALLS.with(|calls| calls.set(calls.get() + 1));
        let len = context.remaining().len();
        match scan(context, 0..len) {
            Some(mut child) => child.skip_token(),
            None => None,
        }
    }

    let mut md = MarkdownIt::empty();
    md.max_nesting = 5;
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![InlineRuleFns {
            run: InlineRunRunner::Static(panic_run),
            check: InlineCheckRunner::Static(same_range),
            marker: '#',
            literal: false,
            pair_probe_reusable: false,
        }],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "#");
    let mut context = scan(&mut state, 0..1).unwrap();
    CALLS.with(|calls| calls.set(0));

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(CALLS.with(Cell::get), 5);
    assert_eq!(context.remaining(), "");
    assert_eq!(context.skip_token(), None);
}

#[test]
fn recursive_check_long_chain_is_linear_and_stack_safe() {
    let mut document = Document::new("", crate::document::Root::new(""));
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    static CALLS: AtomicUsize = AtomicUsize::new(0);

    fn nested(context: &mut InlineState<'_>) -> Option<usize> {
        CALLS.fetch_add(1, Ordering::SeqCst);
        if !context.remaining().starts_with('^') {
            return None;
        }
        match scan(context, 1..context.remaining().len()) {
            Some(mut child) => child.skip_token().map(|len| 1 + len),
            None => None,
        }
    }

    const CHAIN: usize = 10_000;
    let mut md = MarkdownIt::empty();
    md.max_nesting = 65_536;
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![InlineRuleFns {
            run: InlineRunRunner::Static(panic_run),
            check: InlineCheckRunner::Static(nested),
            marker: '^',
            literal: false,
            pair_probe_reusable: false,
        }],
    };
    let source = "^".repeat(CHAIN) + "x";
    let mut state = check_state(&mut document, &md, &ruleset, &source);
    let mut context = scan(&mut state, 0..source.len()).unwrap();

    CALLS.store(0, Ordering::SeqCst);
    let start = Instant::now();
    let token = context.skip_token().unwrap();
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(token, source.len());
    assert_eq!(CALLS.load(Ordering::SeqCst), CHAIN);
    assert_eq!(context.skip_token(), None);
}

#[test]
fn check_dispatch_keeps_wildcard_position() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![
            check_rule(|_| Some(1)),
            InlineRuleFns {
                run: InlineRunRunner::Static(panic_run),
                check: InlineCheckRunner::Static(|_| {
                    panic!("specific rule must not run after a wildcard match")
                }),
                marker: 'x',
                literal: false,
                pair_probe_reusable: false,
            },
        ],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
}

#[test]
fn check_html_effects_stay_in_the_session() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::block::paragraph::add(&mut md);
    crate::plugins::html::html_inline::add(&mut md);
    let ruleset = md.inline.rules();
    let source = "<a title=']'>x</a>";
    let mut state = check_state(&mut document, &md, ruleset, source);
    let mut context = scan(&mut state, 0..source.len()).unwrap();

    let token = context.skip_token().unwrap();
    assert_eq!(token, 13);
    assert_eq!(context.link_level, 1);
    assert_eq!(context.skip_token().unwrap(), (14) - (13));
    assert_eq!(context.skip_token().unwrap(), (18) - (14));
    assert_eq!(context.link_level, 0);
    assert!(context.skip_token().is_none());
    assert_eq!(state.link_level, 0);
    assert_eq!(state.pos, 0);
    assert_eq!(scan(&mut state, 0..source.len()).unwrap().link_level, 0);
}

#[test]
fn invalid_check_effect_panics_and_preserves_context() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|context| {
            context.link_level = context
                .link_level
                .checked_add(1)
                .expect("check link level overflow");
            Some(1)
        })],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    state.link_level = i32::MAX;
    let mut context = scan(&mut state, 0..1).unwrap();
    assert_eq!(context.remaining(), "x");
    assert_eq!(context.link_level, i32::MAX);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| context.skip_token()));
    assert!(result.is_err());
    assert_eq!(context.remaining(), "x");
    assert_eq!(context.link_level, i32::MAX);
    assert_eq!(state.link_level, i32::MAX);
}

struct LaterMarkerCheck;

impl InlineRule for LaterMarkerCheck {
    const MARKER: char = '*';

    fn check(_: &mut InlineState<'_>) -> Option<usize> {
        Some(1)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        panic_run(state)
    }
}

struct LaterUnderscoreCheck;

impl InlineRule for LaterUnderscoreCheck {
    const MARKER: char = '_';

    fn check(_: &mut InlineState<'_>) -> Option<usize> {
        Some(1)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        panic_run(state)
    }
}

struct LaterUnicodeMarkerCheck;

impl InlineRule for LaterUnicodeMarkerCheck {
    const MARKER: char = '雪';

    fn check(_: &mut InlineState<'_>) -> Option<usize> {
        Some('雪'.len_utf8())
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        panic_run(state)
    }
}

struct ExpectLinkLevelOne;

impl InlineRule for ExpectLinkLevelOne {
    const MARKER: char = '[';

    fn check(context: &mut InlineState<'_>) -> Option<usize> {
        assert_eq!(context.link_level, 1);
        Some(1)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        panic_run(state)
    }
}

#[derive(Debug)]
struct RecordingFormatter {
    calls: Arc<Mutex<Vec<String>>>,
    reject: bool,
}

impl LinkFormatter for RecordingFormatter {
    fn validate_link(&self, url: &str) -> Option<()> {
        self.calls.lock().unwrap().push(format!("validate:{url}"));
        if self.reject { None } else { Some(()) }
    }

    fn normalize_link(&self, url: &str) -> String {
        self.calls.lock().unwrap().push(format!("normalize:{url}"));
        url.to_owned()
    }

    fn normalize_link_text(&self, url: &str) -> String {
        self.calls.lock().unwrap().push(format!("text:{url}"));
        url.to_owned()
    }
}

#[test]
fn check_newline_consumes_one_byte_and_resets_pending() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::inline::newline::add(&mut md);
    let ruleset = md.inline.rules();
    let mut state = check_state(&mut document, &md, ruleset, "a  \n \tb");
    let scan_end = state.pos_max;
    let mut context = scan(&mut state, 0..scan_end).unwrap();

    assert_eq!(context.skip_token().unwrap(), 3);
    assert_eq!(context.trailing_text(), "a  ");

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.trailing_text(), "");

    assert_eq!(context.skip_token().unwrap(), 3);
    assert_eq!(context.trailing_text(), " \tb");
    assert!(context.skip_token().is_none());
    assert_eq!(state.pending_text, None);
}

#[test]
fn check_entity_uses_raw_byte_length() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::inline::entity::add(&mut md);
    let ruleset = md.inline.rules();

    for (source, len) in [
        ("&#91;", 5),
        ("&#x5D;", 6),
        ("&amp;", 5),
        ("&#0;", 4),
        ("&#x110000;", 10),
    ] {
        let mut state = check_state(&mut document, &md, ruleset, source);
        let mut context = scan(&mut state, 0..source.len()).unwrap();
        assert_eq!(context.skip_token().unwrap(), (len), "{source}");
        assert!(context.skip_token().is_none(), "{source}");
    }
}

#[test]
fn check_unknown_and_truncated_entities_fall_back_to_text() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::inline::entity::add(&mut md);
    let ruleset = md.inline.rules();

    for source in ["&notanentity;", "&#x;", "&amp"] {
        let mut state = check_state(&mut document, &md, ruleset, source);
        let mut context = scan(&mut state, 0..source.len()).unwrap();
        assert_eq!(context.skip_token().unwrap(), 1, "{source}");
        assert_eq!(
            context.skip_token().unwrap(),
            (source.len()) - (1),
            "{source}"
        );
        assert!(context.skip_token().is_none(), "{source}");
    }

    let mut state = check_state(&mut document, &md, ruleset, "&amp;");
    let mut short = scan(&mut state, 0..4).unwrap();
    assert_eq!(short.skip_token().unwrap(), 1);
    let mut long = scan(&mut state, 0..5).unwrap();
    assert_eq!(long.skip_token().unwrap(), 5);
}

#[test]
fn check_emphasis_defers_to_later_same_marker_rule() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::inline::emphasis::add(&mut md);
    md.inline.add_rule::<LaterMarkerCheck>();
    let ruleset = md.inline.rules();

    let mut state = check_state(&mut document, &md, ruleset, "*");
    let mut context = scan(&mut state, 0..1).unwrap();
    assert_eq!(context.skip_token().unwrap(), 1);

    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::inline::emphasis::add(&mut md);
    md.inline.add_rule::<LaterUnderscoreCheck>();
    let ruleset = md.inline.rules();

    let mut state = check_state(&mut document, &md, ruleset, "_");
    let mut context = scan(&mut state, 0..1).unwrap();
    assert_eq!(context.skip_token().unwrap(), 1);
}

#[test]
fn check_emphasis_defers_for_unicode_marker() {
    let mut document = Document::new("", crate::document::Root::new(""));
    fn node(document: &mut Document) -> NodeId {
        document.create_node(Text::new(""))
    }

    let mut md = MarkdownIt::empty();
    crate::parser::inline::helpers::emph_pair::add_with::<'雪', 1, true>(&mut md, node);
    md.inline.add_rule::<LaterUnicodeMarkerCheck>();
    let ruleset = md.inline.rules();

    let mut state = check_state(&mut document, &md, ruleset, "雪");
    let mut context = scan(&mut state, 0..3).unwrap();
    assert_eq!(context.skip_token().unwrap(), 3);
}

#[test]
fn check_html_special_cutoff_is_shared_across_sessions() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    crate::plugins::html::html_inline::add(&mut md);
    let ruleset = md.inline.rules();
    let mut state = check_state(&mut document, &md, ruleset, "<!-- [ -->");
    state.inline_ext.insert(SessionScratch(41));
    let node = state.document.create_node(Text::new("sentinel"));
    state.nodes.push(node);
    let before = check_parent_snapshot(&state);

    // The short window has no comment closer, which disables special HTML for
    // the rest of the root inline source, matching markdown-it.
    let mut short = scan(&mut state, 0..5).unwrap();
    while short.skip_token().is_some() {}

    let scan_end = state.pos_max;
    let mut long = scan(&mut state, 0..scan_end).unwrap();
    assert_eq!(long.skip_token(), Some(1));
    let mut consumed = 1;
    while let Some(len) = long.skip_token() {
        consumed += len;
    }
    assert_eq!(consumed, scan_end);

    let scan_end = state.pos_max;
    let mut long_first = scan(&mut state, 0..scan_end).unwrap();
    assert_eq!(long_first.skip_token(), Some(1));
    let mut short_after = scan(&mut state, 0..5).unwrap();
    while short_after.skip_token().is_some() {}
    assert_eq!(check_parent_snapshot(&state), before);
}

#[cfg(debug_assertions)]
#[test]
fn invalid_check_length_panics_and_preserves_pending() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![
            InlineRuleFns {
                run: InlineRunRunner::Static(panic_run),
                check: InlineCheckRunner::Static(|context| {
                    if context.remaining() == "aa" {
                        context.push_text(context.pos, context.pos + 1);
                        Some(1)
                    } else {
                        None
                    }
                }),
                marker: 'a',
                literal: false,
                pair_probe_reusable: false,
            },
            InlineRuleFns {
                run: InlineRunRunner::Static(panic_run),
                check: InlineCheckRunner::Static(|_| Some(0)),
                marker: 'a',
                literal: false,
                pair_probe_reusable: false,
            },
        ],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "aa");
    state.link_level = 2;
    state.inline_ext.insert(SessionScratch(41));
    let node = state.document.create_node(Text::new("sentinel"));
    state.nodes.push(node);
    let before = check_parent_snapshot(&state);
    let mut context = scan(&mut state, 0..2).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.trailing_text(), "a");
    assert_eq!(context.link_level, 2);
    assert_eq!(context.remaining(), "a");

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| context.skip_token()));
    assert!(result.is_err());
    assert_eq!(context.remaining(), "a");
    assert_eq!(context.trailing_text(), "a");
    assert_eq!(context.link_level, 2);
    assert_eq!(state.link_level, 2);
    assert_eq!(check_parent_snapshot(&state), before);
}

#[test]
fn invalid_check_effect_underflow_panics_and_preserves_context() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|context| {
            context.link_level = context
                .link_level
                .checked_add(-1)
                .expect("check link level overflow");
            Some(1)
        })],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    state.link_level = i32::MIN;
    let mut context = scan(&mut state, 0..1).unwrap();
    assert_eq!(context.remaining(), "x");
    assert_eq!(context.link_level, i32::MIN);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| context.skip_token()));
    assert!(result.is_err());
    assert_eq!(context.remaining(), "x");
    assert_eq!(context.link_level, i32::MIN);
    assert_eq!(state.link_level, i32::MIN);
}

#[test]
fn check_html_level_is_read_by_later_rules_and_inherited_from_parent() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    crate::plugins::html::html_inline::add(&mut md);
    md.inline.add_rule::<ExpectLinkLevelOne>();
    let ruleset = md.inline.rules();
    let source = "<a>[";
    let mut state = check_state(&mut document, &md, ruleset, source);
    let mut context = scan(&mut state, 0..source.len()).unwrap();

    assert_eq!(context.skip_token().unwrap(), 3);
    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.link_level, 1);
    assert_eq!(state.link_level, 0);

    let mut inherited = check_state_with_level(&mut document, &md, ruleset, source, 5);
    let context = scan(&mut inherited, 0..source.len()).unwrap();
    assert_eq!(context.link_level, 5);
    assert_eq!(inherited.link_level, 5);
}

#[test]
fn check_html_lone_closing_tag_keeps_negative_level() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    crate::plugins::html::html_inline::add(&mut md);
    let ruleset = md.inline.rules();
    let source = "</a></A>";
    let mut state = check_state(&mut document, &md, ruleset, source);
    let mut context = scan(&mut state, 0..source.len()).unwrap();

    assert_eq!(context.skip_token().unwrap(), 4);
    assert_eq!(context.link_level, -1);
    assert_eq!(context.skip_token().unwrap(), 4);
    assert_eq!(context.link_level, -2);
    assert!(context.skip_token().is_none());
    assert_eq!(state.link_level, 0);
}

#[test]
fn check_autolink_email_normalizes_mailto_before_validate() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::inline::autolink::add(&mut md);
    md.link_formatter = Box::new(RecordingFormatter {
        calls: calls.clone(),
        reject: false,
    });
    let ruleset = md.inline.rules();
    let source = "<foo@example.com>";
    let mut state = check_state(&mut document, &md, ruleset, source);
    let mut context = scan(&mut state, 0..source.len()).unwrap();

    assert_eq!(context.skip_token().unwrap(), source.len());
    drop(context);
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            "normalize:mailto:foo@example.com".to_owned(),
            "validate:mailto:foo@example.com".to_owned(),
            "text:foo@example.com".to_owned(),
        ]
    );
}

fn check_state_with_level<'a>(
    document: &'a mut Document,
    md: &'a MarkdownIt,
    ruleset: &'a RuleSet,
    source: &str,
    link_level: i32,
) -> InlineState<'a> {
    let mut state = check_state(document, md, ruleset, source);
    state.link_level = link_level;
    state
}

#[test]
fn child_link_level_override_is_isolated() {
    let mut document = Document::new("", crate::document::Root::new(""));
    fn emit(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let initial = state.link_level;
        let len = state.remaining().len();
        let check = scan(state, 0..len).unwrap();
        assert_eq!(check.link_level, initial);
        assert_eq!(state.depth, 1);
        assert!(state.inline_ext.get::<SessionScratch>().is_none());
        state.inline_ext.insert(SessionScratch(0));
        state.link_level = 99;
        Some((
            Some(state.document.create_node(Text::new(initial.to_string()))),
            len,
        ))
    }

    let md = MarkdownIt::empty();
    let ruleset = RuleSet {
        runs: vec![run_rule(emit)],
        checks: vec![],
    };
    let mut state = parent_state(&mut document, &md, &ruleset);
    // This fixture's parent link level is 2; range 1..10 excludes braces.
    let inherited = state.parse_subrange(1..10).unwrap();
    assert_eq!(
        state
            .document
            .node(inherited[0])
            .cast::<Text>()
            .unwrap()
            .as_str(),
        "2"
    );

    for level in [3, -1] {
        let children = state
            .parse_child_at(1..10, state.depth.saturating_add(1), level, |_| {})
            .unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(
            state
                .document
                .node(children[0])
                .cast::<Text>()
                .unwrap()
                .as_str(),
            level.to_string()
        );
        #[cfg(feature = "sourcemap")]
        assert_eq!(
            state.document.node(children[0]).srcmap(),
            state.document.node(inherited[0]).srcmap()
        );
    }

    assert_eq!((state.pos, state.pos_max, state.link_level), (3, 14, 2));
    assert_eq!(state.pending_text, Some((0, 3)));
    assert_eq!(state.inline_ext.get::<SessionScratch>().unwrap().0, 41);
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
}

#[test]
fn child_link_level_override_keeps_range_and_depth_rules() {
    let mut document = Document::new("", crate::document::Root::new(""));
    let mut md = MarkdownIt::empty();
    md.max_nesting = 1;
    let ruleset = RuleSet {
        runs: vec![run_rule(|_| panic!("depth limit must skip rules"))],
        checks: vec![],
    };
    let mut state = parent_state(&mut document, &md, &ruleset);
    assert!(
        state
            .parse_child_at(0..12, state.depth.saturating_add(1), 3, |_| {})
            .is_none()
    );
    assert!(
        state
            .parse_child_at(3..4, state.depth.saturating_add(1), 3, |_| {})
            .is_none()
    );
    assert!(
        state
            .parse_child_at(0..0, state.depth.saturating_add(1), 3, |_| {})
            .unwrap()
            .is_empty()
    );
    let children = state
        .parse_child_at(0..11, state.depth.saturating_add(1), 3, |_| {})
        .unwrap();
    assert_eq!(
        state
            .document
            .node(children[0])
            .cast::<Text>()
            .unwrap()
            .as_str(),
        "{ 雪\n次 }"
    );
    assert_eq!(state.link_level, 2);
}

fn test_mapping(entries: &[(usize, usize)]) -> crate::parser::inline::InlineMapping {
    #[cfg(feature = "sourcemap")]
    {
        entries.to_vec()
    }
    #[cfg(not(feature = "sourcemap"))]
    {
        let _ = entries;
        crate::parser::inline::InlineMapping
    }
}

#[cfg(debug_assertions)]
#[test]
fn run_contract_rejects_invalid_consumption() {
    let cases: &[(&str, InlineRunFn, &str)] = &[
        ("zero", |_| Some((None, 0)), "invalid run length"),
        ("past window", |_| Some((None, 3)), "invalid run length"),
        (
            "overflow",
            |_| Some((None, usize::MAX)),
            "invalid run length",
        ),
        ("split UTF-8", |_| Some((None, 1)), "invalid run length"),
        (
            "rewind without progress",
            |s| {
                s.pos = 0;
                Some((None, 1))
            },
            "invalid run length",
        ),
        (
            "invalid start",
            |s| {
                s.pos = 2;
                Some((None, 1))
            },
            "invalid run length",
        ),
        (
            "failed cursor",
            |s| {
                s.pos += 1;
                None
            },
            "changed cursor on no match",
        ),
        (
            "success window",
            |s| {
                s.pos_max += 1;
                Some((None, 1))
            },
            "changed the source window",
        ),
        (
            "failed window",
            |s| {
                s.pos_max -= 1;
                None
            },
            "changed the source window",
        ),
    ];
    for &(name, run, expected) in cases {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let md = MarkdownIt::empty();
            let mut document = Document::new("", crate::document::Root::new(""));
            let ruleset = RuleSet {
                runs: vec![run_rule(run)],
                checks: vec![],
            };
            // Window contains only é; the following x must remain inaccessible.
            let mut state = InlineState::new(&mut document, "aéx", 1, 3, &md, &ruleset, 0, 0);
            state.tokenize();
        }));
        let panic = result.expect_err(name);
        let message = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("");
        assert!(message.contains(expected), "{name}: {message}");
    }
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid run length 0")]
fn run_rejects_zero_consumption_in_all_builds() {
    let md = MarkdownIt::empty();
    let mut document = Document::new("", crate::document::Root::new(""));
    let ruleset = RuleSet {
        runs: vec![run_rule(|_| Some((None, 0)))],
        checks: vec![],
    };
    let mut state = InlineState::new(&mut document, "aéx", 1, 3, &md, &ruleset, 0, 0);
    state.tokenize();
}

#[test]
fn run_contract_allows_rewind_with_progress_and_consume_only() {
    let md = MarkdownIt::empty();
    let mut document = Document::new("", crate::document::Root::new(""));
    let ruleset = RuleSet {
        runs: vec![run_rule(|s| {
            s.pos -= 1;
            Some((None, 3))
        })],
        checks: vec![],
    };
    let mut state = InlineState::new(&mut document, "aé", 1, 3, &md, &ruleset, 0, 0);
    state.tokenize();
    assert_eq!(state.pos, 3);
    assert!(state.nodes().is_empty());
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid check length")]
fn check_rejects_overflow_length() {
    let md = MarkdownIt::empty();
    let mut document = Document::new("", crate::document::Root::new(""));
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|_| Some(usize::MAX))],
    };
    let mut state = InlineState::new(&mut document, "xy", 1, 2, &md, &ruleset, 0, 0);
    state.skip_token();
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "inline rule 0 check")]
fn check_rejects_cursor_change_on_no_match() {
    let md = MarkdownIt::empty();
    let mut document = Document::new("", crate::document::Root::new(""));
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|s| {
            s.pos += 1;
            None
        })],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "xy");
    state.skip_token();
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "inline rule 0 check")]
fn check_rejects_window_change_on_match() {
    let md = MarkdownIt::empty();
    let mut document = Document::new("", crate::document::Root::new(""));
    let ruleset = RuleSet {
        runs: vec![],
        checks: vec![check_rule(|s| {
            s.pos_max -= 1;
            Some(1)
        })],
    };
    let mut state = check_state(&mut document, &md, &ruleset, "xy");
    state.skip_token();
}

#[test]
fn contextual_pair_scan_preserves_parent_cursor_text_and_arena() {
    use crate::parser::inline::helpers::paired_span::{self, PairOptions};

    let source = "前@[包含 `]` 的文字]尾";
    let md = MarkdownIt::new();
    let mut document = Document::new(source, crate::document::Root::new(source));
    let ruleset = md.inline.rules();
    let mut state = InlineState::new(&mut document, source, 0, source.len(), &md, ruleset, 0, 0);
    state.push_text(0, "前".len());
    let arena_len = state.document.len();
    for _ in 0..2 {
        let matched =
            paired_span::scan_inline(&mut state, "前@".len(), &PairOptions::new("[", "]")).unwrap();
        assert_eq!(
            &source["前@".len() + matched.body.start.."前@".len() + matched.body.end],
            "包含 `]` 的文字"
        );
        assert_eq!(matched.consumed, "[包含 `]` 的文字]".len());
        assert_eq!(state.pos, 0);
        assert_eq!(state.pos_max, source.len());
        assert_eq!(state.depth, 0);
        assert_eq!(state.trailing_text(), "前");
        assert!(state.nodes().is_empty());
        assert_eq!(state.document.len(), arena_len);
    }
    assert!(
        paired_span::scan_inline(&mut state, "前@".len(), &PairOptions::new("[", "missing"))
            .is_none()
    );
    assert_eq!(state.pos, 0);
    assert_eq!(state.trailing_text(), "前");
    assert_eq!(state.document.len(), arena_len);
}

#[test]
fn contextual_and_literal_scans_agree_without_opaque_constructs() {
    use crate::parser::inline::helpers::paired_span::{
        self,
        EscapePolicy,
        NestingPolicy,
        PairOptions,
    };

    let md = MarkdownIt::new();
    let ruleset = md.inline.rules();
    let sources = [
        "«a»",
        "«a«b»»",
        "«a\\»b»",
        "«»",
        "«a\nb»",
        "«a»tail",
        "«a",
        "a»",
        "«🦀»",
        "«a«b»",
    ];
    for source in sources {
        for escape in [EscapePolicy::None, EscapePolicy::Backslash] {
            for nesting in [NestingPolicy::None, NestingPolicy::SamePair] {
                for allow_empty in [false, true] {
                    for allow_line_breaks in [false, true] {
                        let options = PairOptions::new("«", "»")
                            .escape(escape)
                            .nesting(nesting)
                            .allow_empty(allow_empty)
                            .allow_line_breaks(allow_line_breaks);
                        let mut document =
                            Document::new(source, crate::document::Root::new(source));
                        let mut state = InlineState::new(
                            &mut document,
                            source,
                            0,
                            source.len(),
                            &md,
                            ruleset,
                            0,
                            0,
                        );
                        let expected = paired_span::scan(source, &options);
                        assert_eq!(
                            paired_span::scan_inline(&mut state, 0, &options),
                            expected,
                            "{source:?} {options:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn contextual_pair_closer_index_respects_child_window_ends() {
    use crate::parser::inline::helpers::paired_span::{self, PairOptions};

    let source = format!("@[{}]]", "雪".repeat(32));
    let source = source.as_str();
    let md = MarkdownIt::new();
    let mut document = Document::new(source, crate::document::Root::new(source));
    let ruleset = md.inline.rules();
    let mut state = InlineState::new(&mut document, source, 0, source.len(), &md, ruleset, 0, 0);
    let options = PairOptions::new("[", "]]");
    assert!(paired_span::scan_inline(&mut state, 1, &options).is_some());
    for end in [source.len() - 2, source.len() - 1] {
        let mut child = state.child_state(0..end).unwrap();
        assert!(paired_span::scan_inline(&mut child, 1, &options).is_none());
    }
    assert!(paired_span::scan_inline(&mut state, 1, &options).is_some());
}

#[test]
fn cached_pair_failure_keeps_closers_visible_from_other_starts_and_windows() {
    use crate::parser::inline::helpers::paired_span::{self, PairOptions};

    let source = format!("«outer «second `{}«inner»` tail", "x".repeat(64));
    let source = source.as_str();
    let md = MarkdownIt::new();
    let mut document = Document::new(source, crate::document::Root::new(source));
    let ruleset = md.inline.rules();
    let mut state = InlineState::new(&mut document, source, 0, source.len(), &md, ruleset, 0, 0);
    let options = PairOptions::new("«", "»");
    let second = source.find("«second").unwrap();
    let inner = source.find("«inner").unwrap();
    let closer_end = inner + "«inner»".len();

    // The first failure indexes raw closers and the second caches a failed
    // suffix. From inside the code span its closer is visible.
    assert!(paired_span::scan_inline(&mut state, 0, &options).is_none());
    assert!(paired_span::scan_inline(&mut state, second, &options).is_none());
    assert_eq!(
        paired_span::scan_inline(&mut state, inner, &options)
            .unwrap()
            .consumed,
        "«inner»".len()
    );

    // A shorter window omits the closing backtick and exposes that same closer.
    let mut child = state.child_state(0..closer_end).unwrap();
    assert_eq!(
        paired_span::scan_inline(&mut child, second, &options)
            .unwrap()
            .consumed,
        closer_end - second
    );
}

#[test]
fn probe_token_until_shortens_only_literal_rules() {
    fn ruleset(literal: bool) -> RuleSet {
        RuleSet {
            runs: vec![],
            checks: vec![InlineRuleFns {
                run: InlineRunRunner::Static(panic_run),
                check: InlineCheckRunner::Static(|state| {
                    let len = state.remaining().len();
                    state.push_text(state.pos, state.pos + len);
                    Some(len)
                }),
                marker: '\0',
                literal,
                pair_probe_reusable: literal,
            }],
        }
    }

    let md = MarkdownIt::new();
    for (literal, expected_len, expected_text) in [(false, 4, ""), (true, 2, "ab")] {
        let ruleset = ruleset(literal);
        let mut document = Document::new("", crate::document::Root::new(""));
        let mut state = check_state(&mut document, &md, &ruleset, "abcd");
        assert_eq!(
            state.probe_token_until(|_| 2),
            Some((expected_len, literal)),
            "{literal}"
        );
        assert_eq!(state.trailing_text(), expected_text, "{literal}");
        assert_eq!(state.pos, expected_len, "{literal}");
    }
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
        let mut document = Document::new(source, crate::document::Root::new(source));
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
