use super::*;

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
    use crate::parser::inline::helpers::code_pair::CodePairScanner;

    let mut document = Document::new("", crate::document::Root::new(""));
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
    use std::cell::Cell;

    let mut document = Document::new("", crate::document::Root::new(""));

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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    let mut document = Document::new("", crate::document::Root::new(""));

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

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn recursive_skip_token_grows_stack_on_small_thread_stack() {
    fn nested(context: &mut InlineState<'_>) -> Option<usize> {
        if !context.remaining().starts_with('^') {
            return None;
        }
        match scan(context, 1..context.remaining().len()) {
            Some(mut child) => child.skip_token().map(|len| 1 + len),
            None => None,
        }
    }

    const CHAIN: usize = 512;
    let token = std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(move || {
            let mut document = Document::new("", crate::document::Root::new(""));
            let mut md = MarkdownIt::empty();
            md.max_nesting = CHAIN as u32 + 16;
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
            let token = context.skip_token().unwrap();
            assert_eq!(context.skip_token(), None);
            token
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(token, CHAIN + 1);
}
