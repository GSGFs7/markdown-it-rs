use super::*;

#[test]
fn compiled_markers_keep_wildcards_and_original_indices() {
    let ruleset = RuleSet::new(
        ['\0', '%', '\0', '雪', '%', '\u{7f}']
            .map(|marker| run_rule_with_marker(panic_run, marker))
            .to_vec(),
    );
    for (marker, expected) in [
        ('\0', &[0, 2][..]),
        ('%', &[0, 1, 2, 4]),
        ('x', &[0, 2]),
        ('\u{7f}', &[0, 2, 5]),
        ('雪', &[0, 2, 3]),
        ('日', &[0, 2]),
    ] {
        let indices: Vec<_> = ruleset.rules.candidates(marker).to_vec();
        assert_eq!(indices, expected, "marker {marker:?}");
    }
}

#[test]
fn compiled_dispatch_matches_naive_filter() {
    // Deterministic xorshift so failures are reproducible.
    fn next(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    let rule_markers = ['\0', '%', '日', '雪', 'x', ']', '\u{7f}', 'é'];
    let probe_markers = [
        '\0',
        '%',
        'a',
        'x',
        ']',
        '日',
        '雪',
        'é',
        '\u{7f}',
        '\u{10ffff}',
    ];
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..200 {
        let len = (next(&mut state) % 12) as usize;
        let entries: Vec<_> = (0..len)
            .map(|_| {
                let marker = rule_markers[(next(&mut state) % 8) as usize];
                run_rule_with_marker(panic_run, marker)
            })
            .collect();
        let ruleset = RuleSet::new(entries.clone());
        for &marker in &probe_markers {
            let expected: Vec<_> = entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.matches_marker(marker))
                .map(|(index, _)| index)
                .collect();
            assert_eq!(
                ruleset.rules.candidates(marker),
                expected.as_slice(),
                "marker {marker:?} in {entries:?}"
            );
            let registered = entries
                .iter()
                .any(|entry| entry.marker == marker && marker != '\0');
            assert_eq!(
                ruleset.rules.has_marker(marker),
                registered,
                "marker {marker:?} in {entries:?}"
            );
        }
        let wildcards = entries.iter().filter(|entry| entry.marker == '\0').count();
        assert_eq!(ruleset.rules.wildcard_count, wildcards);
    }
}

#[test]
fn normal_parse_does_not_call_check() {
    let mut document = Document::new(crate::document::Root::new());
    fn emit(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let content = state.remaining().to_owned();
        Some((
            Some(state.document.create_node(Text::new(content))),
            state.remaining().len(),
        ))
    }
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![
        run_rule(emit),
        check_rule(|_| panic!("normal parsing must not call check")),
    ]);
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
    let mut document = Document::new(crate::document::Root::new());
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
    let ruleset = RuleSet::new(vec![
        run_rule_with_marker(panic_run_with, '!'),
        run_rule(consume_all),
    ]);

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
    let mut document = Document::new(crate::document::Root::new());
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
    let ruleset = RuleSet::new(vec![
        run_rule_with_marker(consume_snow, '雪'),
        run_rule(consume_all),
    ]);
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
    let mut document = Document::new(crate::document::Root::new());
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
    let marker_first = RuleSet::new(vec![
        run_rule_with_marker(consume_x, 'x'),
        run_rule(consume_all),
    ]);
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
    let wildcard_first = RuleSet::new(vec![
        run_rule(consume_all),
        run_rule_with_marker(panic_run, 'x'),
    ]);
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
    let mut document = Document::new(crate::document::Root::new());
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
    let ruleset = RuleSet::new(vec![check_rule(check_sequence)]);
    let mut state = check_state(&mut document, &md, &ruleset, "abc");
    let mut context = scan(&mut state, 0..3).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token(), None);
    assert_eq!(context.trailing_text(), "c");

    assert_eq!(state.pending_text, None);
    assert_eq!(
        (state.pos, state.pos_max, state.links.link_level),
        (0, 3, 0)
    );
}

#[test]
fn check_stops_at_nesting_limit() {
    let mut document = Document::new(crate::document::Root::new());
    let mut md = MarkdownIt::empty();
    md.max_nesting = 1;
    let ruleset = RuleSet::new(vec![check_rule(|_| {
        panic!("nesting limit must skip checks")
    })]);
    let mut state = check_state(&mut document, &md, &ruleset, "abc");
    let mut context = scan(&mut state, 0..3).unwrap();
    let mut deep = scan(&mut context, 0..3).unwrap();

    assert_eq!(deep.skip_token().unwrap(), 3);
    assert_eq!(deep.skip_token(), None);
}

#[test]
fn nesting_limit_decision_is_shared_with_shallower_scans() {
    let mut document = Document::new(crate::document::Root::new());
    let mut md = MarkdownIt::empty();
    md.max_nesting = 1;
    let ruleset = RuleSet::new(vec![check_rule(|_| {
        panic!("cached cutoff must skip checks")
    })]);
    let mut state = check_state(&mut document, &md, &ruleset, "前abc");
    {
        let mut deep = state
            .child_state_at(3..6, 2, LinkContext::default())
            .unwrap();
        assert_eq!(deep.skip_token(), Some(3));
    }
    // A different start with the same end still observes the absolute cursor
    // recorded by the nested scan.
    let mut shallow = state
        .child_state_at(0..6, 0, LinkContext::default())
        .unwrap();
    shallow.pos = 3;
    assert_eq!(shallow.skip_token(), Some(3));
    assert_eq!(shallow.trailing_text(), "abc");
    assert_eq!(shallow.skip_token(), None);
}

#[test]
fn nesting_limit_decisions_are_isolated_by_range_end() {
    let mut document = Document::new(crate::document::Root::new());
    let mut md = MarkdownIt::empty();
    md.max_nesting = 1;
    let ruleset = RuleSet::new(vec![]);
    // Test both short-to-long and long-to-short reuse of the same source.
    for (truncated_end, other_end) in [(5, 7), (7, 5)] {
        let mut state = check_state(&mut document, &md, &ruleset, "前abcd");
        {
            let mut deep = state
                .child_state_at(3..truncated_end, 2, LinkContext::default())
                .unwrap();
            assert_eq!(deep.skip_token(), Some(truncated_end - 3));
        }
        let mut shallow = state
            .child_state_at(3..other_end, 0, LinkContext::default())
            .unwrap();
        assert_eq!(shallow.skip_token(), Some(1));
        assert_eq!(shallow.remaining().len(), other_end - 4);
    }
}

#[test]
fn check_no_match_falls_through_to_lower_priority_rules() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![
        InlineRuleFns {
            run: InlineRunRunner::Static(panic_run),
            check: InlineCheckRunner::Static(|_| None),
            marker: 'x',
            literal: false,
        },
        InlineRuleFns {
            run: InlineRunRunner::Static(panic_run),
            check: InlineCheckRunner::Static(|_| Some(1)),
            marker: 'x',
            literal: false,
        },
    ]);
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token(), None);
    assert_eq!(context.remaining(), "");
}

#[test]
fn check_dispatch_skips_non_matching_markers() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![InlineRuleFns {
        run: InlineRunRunner::Static(panic_run),
        check: InlineCheckRunner::Static(|_| panic!("marker must filter check dispatch")),
        marker: 'y',
        literal: false,
    }]);
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.skip_token(), None);
}

#[test]
fn check_dispatch_keeps_wildcard_position() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![
        check_rule(|_| Some(1)),
        InlineRuleFns {
            run: InlineRunRunner::Static(panic_run),
            check: InlineCheckRunner::Static(|_| {
                panic!("specific rule must not run after a wildcard match")
            }),
            marker: 'x',
            literal: false,
        },
    ]);
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid check length 0")]
fn check_rejects_zero_length() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![check_rule(|_| Some(0))]);
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();
    let _ = context.skip_token();
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid check length 2")]
fn check_rejects_out_of_bounds_length() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![check_rule(|_| Some(2))]);
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();
    let _ = context.skip_token();
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid check length 1")]
fn check_rejects_non_utf8_length() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![check_rule(|_| Some(1))]);
    let mut state = check_state(&mut document, &md, &ruleset, "éx");
    let mut context = scan(&mut state, 0..3).unwrap();
    let _ = context.skip_token();
}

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
        #[cfg(debug_assertions)]
        (
            "failed cursor",
            |s| {
                s.pos += 1;
                None
            },
            "changed cursor on no match",
        ),
        #[cfg(debug_assertions)]
        (
            "success window",
            |s| {
                s.pos_max += 1;
                Some((None, 1))
            },
            "changed the source window",
        ),
        #[cfg(debug_assertions)]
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
            let mut document = Document::new(crate::document::Root::new());
            let ruleset = RuleSet::new(vec![run_rule(run)]);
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
        #[cfg(debug_assertions)]
        assert!(message.contains("at byte"), "{name}: {message}");
        assert_eq!(
            message.contains("source:"),
            cfg!(debug_assertions),
            "{name}: {message}"
        );
    }
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(
    expected = "inline rule custom-inline-rule changed cursor on no match\n  at byte 0, window end 1\n  source: \"x\""
)]
fn run_cursor_violation_reports_rule_name_and_source() {
    let md = MarkdownIt::empty();
    let mut document = Document::new(crate::document::Root::new());
    let ruleset = RuleSet::new_named(
        "custom-inline-rule",
        run_rule(|state| {
            state.pos += 1;
            None
        }),
    );
    let mut state = InlineState::new(&mut document, "x", 0, 1, &md, &ruleset, 0, 0);
    state.tokenize();
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "inline rule custom-inline-rule reported invalid run length 0")]
fn run_panic_uses_registered_rule_name() {
    let md = MarkdownIt::empty();
    let mut document = Document::new(crate::document::Root::new());
    let ruleset = RuleSet::new_named("custom-inline-rule", run_rule(|_| Some((None, 0))));
    let mut state = InlineState::new(&mut document, "x", 0, 1, &md, &ruleset, 0, 0);
    state.tokenize();
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(
    expected = "inline rule custom-check-rule reported invalid check length 2\n  at byte 0, remaining 1 bytes\n  source: \"x\""
)]
fn check_panic_reports_rule_name() {
    let md = MarkdownIt::empty();
    let mut document = Document::new(crate::document::Root::new());
    let ruleset = RuleSet::new_named("custom-check-rule", check_rule(|_| Some(2)));
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    let mut context = scan(&mut state, 0..1).unwrap();
    let _ = context.skip_token();
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid run length 0")]
fn run_rejects_zero_consumption_in_all_builds() {
    let md = MarkdownIt::empty();
    let mut document = Document::new(crate::document::Root::new());
    let ruleset = RuleSet::new(vec![run_rule(|_| Some((None, 0)))]);
    let mut state = InlineState::new(&mut document, "aéx", 1, 3, &md, &ruleset, 0, 0);
    state.tokenize();
}

#[test]
fn run_contract_allows_rewind_with_progress_and_consume_only() {
    let md = MarkdownIt::empty();
    let mut document = Document::new(crate::document::Root::new());
    let ruleset = RuleSet::new(vec![run_rule(|s| {
        s.pos -= 1;
        Some((None, 3))
    })]);
    let mut state = InlineState::new(&mut document, "aé", 1, 3, &md, &ruleset, 0, 0);
    state.tokenize();
    assert_eq!(state.pos, 3);
    assert!(state.nodes().is_empty());
}

#[test]
#[should_panic(expected = "inline rule 0 reported invalid check length")]
fn check_rejects_overflow_length() {
    let md = MarkdownIt::empty();
    let mut document = Document::new(crate::document::Root::new());
    let ruleset = RuleSet::new(vec![check_rule(|_| Some(usize::MAX))]);
    let mut state = InlineState::new(&mut document, "xy", 1, 2, &md, &ruleset, 0, 0);
    state.skip_token();
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "inline rule 0 check")]
fn check_rejects_cursor_change_on_no_match() {
    let md = MarkdownIt::empty();
    let mut document = Document::new(crate::document::Root::new());
    let ruleset = RuleSet::new(vec![check_rule(|s| {
        s.pos += 1;
        None
    })]);
    let mut state = check_state(&mut document, &md, &ruleset, "xy");
    state.skip_token();
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "inline rule 0 check")]
fn check_rejects_window_change_on_match() {
    let md = MarkdownIt::empty();
    let mut document = Document::new(crate::document::Root::new());
    let ruleset = RuleSet::new(vec![check_rule(|s| {
        s.pos_max -= 1;
        Some(1)
    })]);
    let mut state = check_state(&mut document, &md, &ruleset, "xy");
    state.skip_token();
}

#[test]
fn invalid_check_effect_panics_and_preserves_context() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![check_rule(|context| {
        context.links.link_level = context
            .links
            .link_level
            .checked_add(1)
            .expect("check link level overflow");
        Some(1)
    })]);
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    state.links.link_level = i32::MAX;
    let mut context = scan(&mut state, 0..1).unwrap();
    assert_eq!(context.remaining(), "x");
    assert_eq!(context.links.link_level, i32::MAX);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| context.skip_token()));
    assert!(result.is_err());
    assert_eq!(context.remaining(), "x");
    assert_eq!(context.links.link_level, i32::MAX);
    assert_eq!(state.links.link_level, i32::MAX);
}

#[cfg(debug_assertions)]
#[test]
fn invalid_check_length_panics_and_preserves_pending() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![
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
        },
        InlineRuleFns {
            run: InlineRunRunner::Static(panic_run),
            check: InlineCheckRunner::Static(|_| Some(0)),
            marker: 'a',
            literal: false,
        },
    ]);
    let mut state = check_state(&mut document, &md, &ruleset, "aa");
    state.links.link_level = 2;
    state.inline_ext.insert(SessionScratch(41));
    let node = state.document.create_node(Text::new("sentinel"));
    state.nodes.push(node);
    let before = check_parent_snapshot(&state);
    let mut context = scan(&mut state, 0..2).unwrap();

    assert_eq!(context.skip_token().unwrap(), 1);
    assert_eq!(context.trailing_text(), "a");
    assert_eq!(context.links.link_level, 2);
    assert_eq!(context.remaining(), "a");

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| context.skip_token()));
    assert!(result.is_err());
    assert_eq!(context.remaining(), "a");
    assert_eq!(context.trailing_text(), "a");
    assert_eq!(context.links.link_level, 2);
    assert_eq!(state.links.link_level, 2);
    assert_eq!(check_parent_snapshot(&state), before);
}

#[test]
fn invalid_check_effect_underflow_panics_and_preserves_context() {
    let mut document = Document::new(crate::document::Root::new());
    let md = MarkdownIt::empty();
    let ruleset = RuleSet::new(vec![check_rule(|context| {
        context.links.link_level = context
            .links
            .link_level
            .checked_add(-1)
            .expect("check link level overflow");
        Some(1)
    })]);
    let mut state = check_state(&mut document, &md, &ruleset, "x");
    state.links.link_level = i32::MIN;
    let mut context = scan(&mut state, 0..1).unwrap();
    assert_eq!(context.remaining(), "x");
    assert_eq!(context.links.link_level, i32::MIN);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| context.skip_token()));
    assert!(result.is_err());
    assert_eq!(context.remaining(), "x");
    assert_eq!(context.links.link_level, i32::MIN);
    assert_eq!(state.links.link_level, i32::MIN);
}
