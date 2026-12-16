use super::*;

fn compile_rules(
    entries: &[(&'static str, super::super::BlockRuleFns)],
) -> super::super::BlockRuleSet {
    #[cfg(debug_assertions)]
    let entries = entries
        .iter()
        .map(|&(name, fns)| (name.into(), fns))
        .collect();
    #[cfg(not(debug_assertions))]
    let entries = entries.iter().map(|&(_, fns)| fns).collect();
    super::super::BlockRuleSet::compile(entries)
}

#[test]
fn recursive_block_rules_switch_current_node_and_nesting_level() {
    use crate::document::{NodeId, Root};
    use crate::parser::block::BlockRule;

    #[derive(Debug)]
    struct Wrapper;

    #[derive(Debug, PartialEq, Eq)]
    struct ObservedLevel(u32);

    struct WrapperScanner;
    impl BlockRule for WrapperScanner {
        fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            if !state.get_line(state.line).starts_with("%%") {
                return None;
            }

            let start = state.line;
            let old_node = std::mem::replace(&mut state.node, state.document.create_node(Wrapper));
            let old_line_max = state.line_max;
            state.line = start + 1;
            state.line_max = (start + 2).min(old_line_max);
            state.tokenize_nested();
            let end = state.line;
            state.line = start;
            state.line_max = old_line_max;
            let node = std::mem::replace(&mut state.node, old_node);
            Some((Some(node), end - start))
        }
    }

    struct LevelProbe;
    impl BlockRule for LevelProbe {
        fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            if state.get_line(state.line) != "hello" {
                return None;
            }
            state.root_ext.insert(ObservedLevel(state.level));
            Some((None, 1))
        }
    }

    let md = MarkdownIt::empty();
    let source = "%%\nhello";
    let mut document = Document::new(Root::new());
    let rules = compile_rules(&[
        (
            std::any::type_name::<WrapperScanner>(),
            super::super::BlockRuleFns {
                check: WrapperScanner::check,
                run: WrapperScanner::run,
                markers: WrapperScanner::MARKERS,
                can_interrupt: true,
            },
        ),
        (
            std::any::type_name::<LevelProbe>(),
            super::super::BlockRuleFns {
                check: LevelProbe::check,
                run: LevelProbe::run,
                markers: LevelProbe::MARKERS,
                can_interrupt: true,
            },
        ),
    ]);
    let mut state = BlockState::new(source, &md, &rules, &mut document);
    state.tokenize();

    let BlockState {
        node: root,
        root_ext,
        document,
        ..
    } = state;
    let wrapper = document.node(document.children(root)[0]);
    assert!(wrapper.is::<Wrapper>());
    assert!(wrapper.children().is_empty());

    assert!(document.node(root).is::<Root>());
    assert_eq!(root_ext.get::<ObservedLevel>(), Some(&ObservedLevel(1)));
}

#[test]
fn run_contract_rejects_invalid_consumption() {
    type Run = fn(&mut BlockState<'_>) -> Option<(Option<NodeId>, usize)>;
    let cases: &[(&str, Run, &str)] = &[
        ("zero", |_| Some((None, 0)), "invalid run length"),
        ("past window", |_| Some((None, 2)), "invalid run length"),
        (
            "overflow",
            |_| Some((None, usize::MAX)),
            "invalid run length",
        ),
        (
            "rewind without progress",
            |s| {
                s.line = 0;
                Some((None, 1))
            },
            "invalid run length",
        ),
        #[cfg(debug_assertions)]
        (
            "failed cursor",
            |s| {
                s.line += 1;
                None
            },
            "changed cursor on no match",
        ),
        #[cfg(debug_assertions)]
        (
            "success window",
            |s| {
                s.line_max += 1;
                Some((None, 1))
            },
            "changed the source window",
        ),
        #[cfg(debug_assertions)]
        (
            "failed window",
            |s| {
                s.line_max -= 1;
                None
            },
            "changed the source window",
        ),
    ];
    for &(name, run, expected) in cases {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let md = MarkdownIt::empty();
            let source = "a\nb\nc";
            let mut document = Document::new(crate::document::Root::new());
            let rules = compile_rules(&[(
                "0",
                super::super::BlockRuleFns {
                    check: |_| None,
                    run,
                    markers: &[],
                    can_interrupt: true,
                },
            )]);
            let mut state = BlockState::new(source, &md, &rules, &mut document);
            state.line = 1;
            state.line_max = 2;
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
        assert!(message.contains("window"), "{name}: {message}");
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
    expected = "block rule custom-block-rule changed cursor on no match\n  at line 0 (window 0..1)\n  source: \"a\""
)]
fn run_cursor_violation_reports_rule_name_and_source() {
    let md = MarkdownIt::empty();
    let source = "a";
    let mut document = Document::new(crate::document::Root::new());
    let rules = compile_rules(&[(
        "custom-block-rule",
        super::super::BlockRuleFns {
            check: |_| None,
            run: |state| {
                state.line += 1;
                None
            },
            markers: &[],
            can_interrupt: true,
        },
    )]);
    let mut state = BlockState::new(source, &md, &rules, &mut document);
    state.tokenize();
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "block rule custom-block-rule reported invalid run length 0")]
fn run_panic_uses_registered_rule_name() {
    let md = MarkdownIt::empty();
    let source = "a";
    let mut document = Document::new(crate::document::Root::new());
    let rules = compile_rules(&[(
        "custom-block-rule",
        super::super::BlockRuleFns {
            check: |_| None,
            run: |_| Some((None, 0)),
            markers: &[],
            can_interrupt: true,
        },
    )]);
    let mut state = BlockState::new(source, &md, &rules, &mut document);
    state.tokenize();
}

#[cfg(debug_assertions)]
struct ZeroRule;

#[cfg(debug_assertions)]
impl crate::parser::block::BlockRule for ZeroRule {
    const MARKERS: &'static [char] = &['@'];

    fn run(_: &mut BlockState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
        Some((None, 0))
    }
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "ZeroRule reported invalid run length 0")]
fn block_rule_panic_uses_type_name_for_typed_rules() {
    let mut md = MarkdownIt::empty();
    md.block.add_rule::<ZeroRule>();
    let _ = md.parse("@bad");
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "@bad")]
fn block_diagnostic_includes_marker_after_long_indent() {
    let mut md = MarkdownIt::empty();
    md.block.add_rule::<ZeroRule>();
    let _ = md.parse(&format!("{}@bad", " ".repeat(100)));
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "@nested")]
fn block_diagnostic_includes_marker_inside_nested_quotes() {
    let mut md = MarkdownIt::builder().build();
    md.block.add_rule::<ZeroRule>().before_all();
    let _ = md.parse(&format!("{}@nested", "> ".repeat(45)));
}

#[test]
#[should_panic(expected = "block rule 0 reported invalid run length 0")]
fn run_rejects_zero_consumption_in_all_builds() {
    let md = MarkdownIt::empty();
    let source = "a\nb\nc";
    let mut document = Document::new(crate::document::Root::new());
    let rules = compile_rules(&[(
        "0",
        super::super::BlockRuleFns {
            check: |_| None,
            run: |_| Some((None, 0)),
            markers: &[],
            can_interrupt: true,
        },
    )]);
    let mut state = BlockState::new(source, &md, &rules, &mut document);
    state.line = 1;
    state.line_max = 2;
    state.tokenize();
}

#[test]
fn run_contract_allows_rewind_with_progress_and_consume_only() {
    let md = MarkdownIt::empty();
    let source = "a\nb";
    let mut document = Document::new(crate::document::Root::new());
    let rules = compile_rules(&[(
        "0",
        super::super::BlockRuleFns {
            check: |_| None,
            run: |s| {
                s.line = 0;
                Some((None, 2))
            },
            markers: &[],
            can_interrupt: true,
        },
    )]);
    let mut state = BlockState::new(source, &md, &rules, &mut document);
    state.line = 1;
    state.tokenize();
    assert_eq!(state.line, 2);
    assert!(state.document.children(state.node).is_empty());
}

#[cfg(feature = "sourcemap")]
#[test]
fn get_map_returns_none_instead_of_panicking_on_bad_lines() {
    let md = MarkdownIt::empty();
    let source = "a\nbbb\nc";
    let mut document = Document::new(crate::document::Root::new());
    let rules = compile_rules(&[]);
    let state = BlockState::new(source, &md, &rules, &mut document);

    assert_eq!(state.get_map(0, 0).unwrap().get_byte_offsets(), (0, 1));
    assert_eq!(state.get_map(1, 2).unwrap().get_byte_offsets(), (2, 7));
    assert!(state.get_map(2, 1).is_none());
    assert!(state.get_map(0, 99).is_none());
    assert!(state.get_map(99, 99).is_none());
}

#[test]
fn tokenize_nested_range_with_prefix_handles_hanging_indent_and_validation() {
    use crate::document::{NodeId, Root};
    use crate::parser::block::BlockRule;

    #[derive(Debug)]
    struct Field(String);

    struct FieldScanner;
    impl BlockRule for FieldScanner {
        fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            let first = state.get_line(state.line());
            let rest = first.strip_prefix(':')?;
            let colon = rest.find(':')?;
            let name = rest[..colon].to_owned();
            let after_colon = colon + 2;
            let prefix_len = after_colon
                + first[after_colon..]
                    .bytes()
                    .take_while(|b| matches!(b, b' ' | b'\t'))
                    .count();

            let start = state.line();
            let mut end = start + 1;
            while end < state.line_max() {
                if !state.is_empty(end) && state.line_indent(end) < 2 {
                    break;
                }
                end += 1;
            }
            let node = state.document.create_node(Field(name));
            let body_indent = state.block_indent() + 2;
            let stop = state.tokenize_nested_range_with_prefix(
                node,
                start..end,
                body_indent,
                |line, _| (line == start).then_some(prefix_len),
            );
            assert_eq!(stop, Some(NestedBlockStop::Completed));
            Some((Some(node), end - start))
        }
    }

    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::add(&mut md);
    md.block
        .add_rule::<FieldScanner>()
        .before_named("paragraph");

    let doc = md.parse(":param x: first line\n  second line\n\n      indented code\n");
    let field = doc.children(doc.root())[0];
    assert_eq!(doc.value::<Field>(field).unwrap().0, "param x");
    let children = doc.children(field);
    assert_eq!(children.len(), 2);
    assert_eq!(
        md.render_document(&doc, "html"),
        "<p>first line\nsecond line</p>\n<pre><code>indented code\n</code></pre>\n"
    );

    // Invalid UTF-8 boundary or out-of-bounds strip returns `None` without mutating state.
    let source = "雪\nnext";
    let mut raw_doc = Document::new(Root::new());
    let rules = md.block.rules();
    let mut state = BlockState::new(source, &md, rules, &mut raw_doc);
    let parent = state.parent_node();
    let before = state.line_offsets.clone();
    assert_eq!(
        state.tokenize_nested_range_with_prefix(parent, 0..2, 0, |line, _| {
            (line == 0).then_some(1) // splits UTF-8 char '雪'
        }),
        None
    );
    assert_eq!(
        state.tokenize_nested_range_with_prefix(parent, 0..2, 0, |line, _| {
            (line == 0).then_some(99) // past line end
        }),
        None
    );
    assert_eq!(
        state
            .line_offsets
            .iter()
            .map(|o| (
                o.content_start(),
                o.first_nonspace(),
                o.indent_nonspace,
                o.inline_content_indent(),
                o.tab_offset(),
            ))
            .collect::<Vec<_>>(),
        before
            .iter()
            .map(|o| (
                o.content_start(),
                o.first_nonspace(),
                o.indent_nonspace,
                o.inline_content_indent(),
                o.tab_offset(),
            ))
            .collect::<Vec<_>>()
    );

    // Virtual indents up to `i32::MAX` remain supported via the overflow path
    // and clean up cleanly after nested parsing finishes.
    for huge_indent in [1usize << 30, i32::MAX as usize] {
        let source = "!x";
        let mut doc = Document::new(Root::new());
        let mut state = BlockState::new(source, &md, rules, &mut doc);
        let parent = state.parent_node();
        assert_eq!(
            state.tokenize_nested_range_with_prefix(parent, 0..1, huge_indent, |_, _| Some(1)),
            Some(NestedBlockStop::Completed),
            "indent={huge_indent}"
        );
        assert!(state.overflow_content_indents.is_none());
        let (lines, _) = state.get_lines(0, 1, 0, false);
        assert_eq!(lines, "!x");
    }

    // Overflowing `content_indent` is respected by `get_lines` inside nested rules
    // (including nested overrides) and restored on exit.
    let source = "!  x";
    let mut doc = Document::new(Root::new());
    let mut state = BlockState::new(source, &md, rules, &mut doc);
    let parent = state.parent_node();
    let indent = (1usize << 30) + 10;
    assert_eq!(
        state.tokenize_nested_range_with_prefix(parent, 0..1, indent, |_, _| Some(1)),
        Some(NestedBlockStop::Completed)
    );
    assert!(state.overflow_content_indents.is_none());
    let para = doc.children(parent)[0];
    let pending = doc.children(para)[0];
    assert_eq!(
        doc.value::<crate::parser::pipeline::PendingInline>(pending)
            .unwrap()
            .content,
        "  x"
    );

    // Zero, multi-line, and late-failing prefix edits restore offsets cleanly.
    let source = "| a\n| b\n| c";
    let mut doc = Document::new(Root::new());
    let mut state = BlockState::new(source, &md, rules, &mut doc);
    let parent = state.parent_node();
    // Seed non-zero tab offsets so restoration is checked for all packed fields.
    for (index, offsets) in state.line_offsets.iter_mut().enumerate() {
        offsets.set_tab_offset((index + 1) as i32);
    }
    let snapshot = |state: &BlockState<'_>| {
        state
            .line_offsets
            .iter()
            .map(|o| {
                (
                    o.content_start(),
                    o.first_nonspace(),
                    o.indent_nonspace,
                    o.inline_content_indent(),
                    o.tab_offset(),
                )
            })
            .collect::<Vec<_>>()
    };
    let original = snapshot(&state);

    // 0 lines stripped
    assert_eq!(
        state.tokenize_nested_range_with_prefix(parent, 0..3, 0, |_, _| None),
        Some(NestedBlockStop::Completed)
    );
    assert_eq!(snapshot(&state), original);

    // Failure on a later line leaves all earlier offsets untouched.
    assert_eq!(
        state.tokenize_nested_range_with_prefix(parent, 0..3, 0, |line, _| {
            Some(if line == 2 { 99 } else { 2 })
        }),
        None
    );
    assert_eq!(snapshot(&state), original);

    // Multi-line prefix stripping (Many path) restores all offsets on exit.
    let multi_parent = state.document.create_node(Root::new());
    assert_eq!(
        state.tokenize_nested_range_with_prefix(multi_parent, 0..3, 0, |_, text| {
            text.starts_with("| ").then_some(2)
        }),
        Some(NestedBlockStop::Completed)
    );
    assert_eq!(snapshot(&state), original);
    let para = state.document.children(multi_parent)[0];
    let pending = state.document.children(para)[0];
    assert_eq!(
        state
            .document
            .value::<crate::parser::pipeline::PendingInline>(pending)
            .unwrap()
            .content,
        "a\nb\nc"
    );

    // Non-zero indent multi-line stripping restores content_indent as well.
    let indented_parent = state.document.create_node(Root::new());
    assert_eq!(
        state.tokenize_nested_range_with_prefix(indented_parent, 0..3, 4, |_, text| {
            text.starts_with("| ").then_some(2)
        }),
        Some(NestedBlockStop::Completed)
    );
    assert_eq!(snapshot(&state), original);
    let para = state.document.children(indented_parent)[0];
    let pending = state.document.children(para)[0];
    assert_eq!(
        state
            .document
            .value::<crate::parser::pipeline::PendingInline>(pending)
            .unwrap()
            .content,
        "a\nb\nc"
    );
}

#[test]
fn tokenize_nested_str_parses_synthesized_blocks_and_shares_root_ext() {
    use crate::document::NodeId;
    use crate::parser::block::BlockRule;

    #[derive(Debug)]
    struct BoxContainer;

    struct BoxScanner;
    impl BlockRule for BoxScanner {
        fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            if state.get_line(state.line()) != "@box" {
                return None;
            }
            let node = state.document.create_node(BoxContainer);
            let stop = state.tokenize_nested_str(
                node,
                "- item **1**\n- [link][ref]\n\n[ref]: https://example.com",
            );
            assert_eq!(stop, NestedBlockStop::Completed);
            Some((Some(node), 1))
        }
    }

    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::add(&mut md);
    md.block.add_rule::<BoxScanner>().before_named("paragraph");

    let doc = md.parse("@box\n\nOutside [ref].");
    assert_eq!(
        md.render_document(&doc, "html"),
        "<ul>\n<li>item <strong>1</strong></li>\n<li><a href=\"https://example.com\">link</a></li>\n</ul>\n<p>Outside <a href=\"https://example.com\">ref</a>.</p>\n"
    );

    #[cfg(feature = "sourcemap")]
    {
        let box_node = doc.children(doc.root())[0];
        let ul = doc.children(box_node)[0];
        assert_eq!(doc.node(ul).srcmap(), None);
    }
}

#[cfg(feature = "sourcemap")]
#[test]
fn tokenize_nested_str_suppresses_sourcemap_for_synthesized_tables() {
    use crate::document::NodeId;
    use crate::parser::block::BlockRule;

    #[derive(Debug)]
    struct SyntheticTableBox;

    struct SyntheticTableScanner;
    impl BlockRule for SyntheticTableScanner {
        fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            if state.get_line(state.line()) != "@" {
                return None;
            }
            let node = state.document.create_node(SyntheticTableBox);
            let _ = state
                .tokenize_nested_str(node, "| head1 | head2 |\n| --- | --- |\n| val1 | val2 |");
            Some((Some(node), 1))
        }
    }

    let mut md = MarkdownIt::new();
    md.block
        .add_rule::<SyntheticTableScanner>()
        .before_named("paragraph");

    let doc = md.parse("@");
    let container = doc.children(doc.root())[0];
    let mut visited = 0usize;
    doc.walk(container, |id| {
        if id != container {
            visited += 1;
            assert_eq!(
                doc.node(id).srcmap(),
                None,
                "synthesized table descendant {} must not carry a sourcemap",
                doc.node(id).name()
            );
        }
    });
    assert!(visited > 0);
}
