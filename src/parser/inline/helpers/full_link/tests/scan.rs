use super::*;
use crate::MarkdownIt;
use crate::document::{Document, Root};

#[test]
fn unclosed_labels_with_html_side_effects_have_bounded_work() {
    use std::cell::Cell;

    use crate::parser::inline::InlineRule;
    use crate::plugins::html::html_inline::HtmlInlineScanner;

    thread_local! {
        static CHECKS: Cell<usize> = const { Cell::new(0) };
    }
    struct CountHtml;
    impl InlineRule for CountHtml {
        const MARKER: char = '<';

        fn check(_: &mut InlineState<'_>) -> Option<usize> {
            CHECKS.with(|checks| {
                checks.set(checks.get() + 1);
                assert!(checks.get() <= 4096, "repeated unclosed label scans");
            });
            None
        }

        fn run(_: &mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
            None
        }
    }

    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::add(&mut md);
    crate::plugins::html::add(&mut md);
    crate::plugins::extra::strikethrough::add(&mut md);
    crate::plugins::extra::mark::add(&mut md);
    crate::plugins::extra::beautify_links::add(&mut md);
    #[cfg(feature = "linkify")]
    crate::plugins::extra::linkify::add(&mut md);
    crate::plugins::extra::tables::add(&mut md);
    crate::plugins::extra::tasklist::add(&mut md);
    #[cfg(feature = "syntect")]
    crate::plugins::extra::syntect::add(&mut md);
    crate::plugins::extra::typographer::add(&mut md);
    crate::plugins::extra::smartquotes::add(&mut md);
    #[cfg(feature = "katex")]
    crate::plugins::extra::math::add(&mut md);
    crate::plugins::extra::footnote::add(&mut md);
    md.inline
        .add_rule::<CountHtml>()
        .before::<HtmlInlineScanner>();
    let seed = String::from_utf8_lossy(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/fuzz/seeds/extras_render/unclosed-anchor-label-regression.md"
    )));
    for source in [
        seed.into_owned(),
        format!("{}<a href='/'>text](x)", "[".repeat(64)),
        format!("{}<?broken](x)", "[".repeat(64)),
        format!("<a>{}leaf](/img)](/img)](/im</a>a*", "![".repeat(64)),
    ] {
        CHECKS.with(|checks| checks.set(0));
        md.render(&source);
    }
}

#[test]
fn image_labels_allow_brackets_containing_a_link() {
    let md = MarkdownIt::new();
    assert_eq!(
        md.render("![[[x](url)] tail](img)"),
        "<p><img src=\"img\" alt=\"[x] tail\"></p>\n",
    );
}

#[test]
fn label_probe_preserves_unmatched_marker_runs() {
    let md = MarkdownIt::new();
    for ticks in [2, 3, 32] {
        let label = format!("{}a", "`".repeat(ticks));
        let source = format!("[{label}](/url) `");
        assert_eq!(
            md.render(&source),
            format!("<p><a href=\"/url\">{label}</a> `</p>\n"),
        );
    }
}

#[test]
fn unmatched_brackets_preserve_the_trailing_empty_link_within_the_nesting_limit() {
    let mut md = MarkdownIt::new();
    for (max_nesting, repeats) in [(4, 2), (100, 82)] {
        md.max_nesting = max_nesting;
        let prefix = format!("[{}", "[a".repeat(repeats));
        assert_eq!(
            md.render(&format!("{prefix}[]()")),
            format!("<p>{prefix}<a href=\"\"></a></p>\n"),
        );
    }
}

#[test]
fn paired_brackets_respect_the_label_scan_nesting_budget() {
    let mut md = MarkdownIt::new();
    for limit in [2, 100] {
        md.max_nesting = limit;
        let open = "[".repeat(limit as usize);
        let close = "]".repeat(limit as usize);
        assert_eq!(
            md.render(&format!("{open}[](){close}(x)")),
            format!("<p>{open}<a href=\"\"></a>{close}(x)</p>\n"),
        );

        let source = format!("{}[x](u){close}(x)", "[a".repeat(limit as usize));
        assert_eq!(md.render(&source), format!("<p>{source}</p>\n"));
    }
}

#[test]
fn a_long_opening_run_preserves_empty_labels_at_the_cutoff() {
    let md = MarkdownIt::new();
    let prefix = "[a".repeat(302);
    assert_eq!(
        md.render(&format!("{prefix}[]()")),
        format!("<p>{prefix}<a href=\"\"></a></p>\n"),
    );
    let source = format!("{prefix}[x](u)");
    assert_eq!(md.render(&source), format!("<p>{source}</p>\n"));
}

#[test]
fn impossible_candidates_do_not_accumulate_cache_entries() {
    let md = MarkdownIt::new();
    for source in ["[a".repeat(256), "[label] ".repeat(256)] {
        let mut document = Document::new(Root::new());
        let mut state = InlineState::new(
            &mut document,
            &source,
            0,
            source.len(),
            &md,
            md.inline.rules(),
            0,
            0,
        );
        for (pos, _) in source.match_indices('[') {
            state.pos = pos;
            assert!(
                scan_candidate(
                    &mut state,
                    0,
                    false,
                    InlineTargetFallback::Reference,
                    None,
                    ScanRetention::None,
                )
                .is_none()
            );
        }
        let shared = state.scan_limit_cache().borrow();
        assert!(shared.link_scan.candidates.is_empty());
        assert!(shared.link_scan.labels.is_empty());
    }
}

#[test]
fn nested_failures_have_a_source_sized_cache() {
    let mut md = MarkdownIt::new();
    md.max_nesting = 20;
    for body in ["雪a", "a `]`"] {
        let n = 256;
        let source = format!("{}{body}{}(x)", "[".repeat(n), "]".repeat(n));
        let mut document = Document::new(Root::new());
        let mut state = InlineState::new(
            &mut document,
            &source,
            0,
            source.len(),
            &md,
            md.inline.rules(),
            0,
            0,
        );
        for pos in 0..n {
            state.pos = pos;
            scan_candidate(
                &mut state,
                0,
                false,
                InlineTargetFallback::Reference,
                None,
                ScanRetention::None,
            );
        }
        let shared = state.scan_limit_cache().borrow();
        let cache = &shared.link_scan;
        assert!(
            cache.candidates.len() + cache.labels.len() + cache.failed_labels.len()
                <= 4 * source.len(),
            "{body}: overlapping failures retained too many scan results: {} candidates, {} labels, {} failed labels",
            cache.candidates.len(),
            cache.labels.len(),
            cache.failed_labels.len(),
        );
    }
}

#[test]
fn reused_boundaries_respect_nesting_budgets_and_new_cutoffs() {
    let mut md = MarkdownIt::new();
    md.max_nesting = 3;
    let source = "[雪](/url)";
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        2,
        0,
    );
    // A boundary established with the smaller remaining budget also fits
    // shallower probes; it must not authorize a deeper one.
    for depth in [2, 1, 0] {
        state.depth = depth;
        assert_eq!(
            scan_candidate(
                &mut state,
                0,
                false,
                InlineTargetFallback::Reference,
                None,
                ScanRetention::Label,
            )
            .unwrap()
            .end,
            source.len(),
        );
        assert_eq!(state.remaining(), source);
    }
    state.depth = 3;
    assert!(
        scan_candidate(
            &mut state,
            0,
            false,
            InlineTargetFallback::Reference,
            None,
            ScanRetention::Label,
        )
        .is_none()
    );
    // A cutoff is source-wide for this window: the earlier successful
    // cache entry cannot revive the label at a shallower depth.
    state.depth = 0;
    assert!(
        scan_candidate(
            &mut state,
            0,
            false,
            InlineTargetFallback::Reference,
            None,
            ScanRetention::Label,
        )
        .is_none()
    );
}

#[test]
fn sequential_outer_candidates_do_not_retain_owned_results() {
    let md = MarkdownIt::new();
    let source = "[label](url) ".repeat(256);
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        &source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );
    for (pos, _) in source.match_indices('[') {
        state.pos = pos;
        assert!(
            scan_candidate(
                &mut state,
                0,
                false,
                InlineTargetFallback::Reference,
                None,
                ScanRetention::None,
            )
            .is_some()
        );
    }
    assert!(
        state
            .scan_limit_cache()
            .borrow()
            .link_scan
            .candidates
            .is_empty()
    );
}

#[test]
fn flat_outer_link_avoids_initializing_scan_limit_cache() {
    let md = MarkdownIt::new();
    let source = "Text with [links](https://example.test) words.";
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );
    state.pos = source.find('[').unwrap();
    let candidate = scan_candidate(
        &mut state,
        0,
        false,
        InlineTargetFallback::Reference,
        None,
        ScanRetention::None,
    )
    .unwrap();
    assert!(matches!(
        candidate.target,
        LinkTarget::Inline { href: Some(href), .. } if href == "https://example.test"
    ));
    assert!(state.scan_limit_cache_if_init().is_none());
}

#[test]
fn child_initialized_shared_ext_is_visible_to_parent() {
    let md = MarkdownIt::new();
    let source = "hello world";
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );
    assert!(state.scan_limit_cache_if_init().is_none());
    {
        let child = state.child_state(0..5).unwrap();
        child.shared_ext().insert(77u32);
    }
    assert!(state.scan_limit_cache_if_init().is_some());
    assert_eq!(state.shared_ext().get::<u32>(), Some(&77));
}

#[test]
fn prefixed_link_probe_at_child_window_boundary_does_not_panic() {
    use crate::parser::inline::InlineRule;

    struct SubrangePrefix;
    impl InlineRule for SubrangePrefix {
        const MARKER: char = '@';

        fn run(state: &mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
            let children = state.parse_subrange(1..2)?;
            for child in children {
                state.push_node(child);
            }
            Some((None, 2))
        }
    }

    let mut md = MarkdownIt::new();
    md.inline.add_rule::<SubrangePrefix>();
    assert_eq!(md.render("@![x](u)"), "<p>!<a href=\"u\">x</a></p>\n");
}

#[test]
fn overlapping_sibling_windows_share_link_preflight_state() {
    let md = MarkdownIt::new();
    let source = format!("[a{}", "x".repeat(300));
    let mut document = Document::new(Root::new());
    let mut parent = InlineState::new(
        &mut document,
        &source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );
    assert!(parent.scan_limit_cache_if_init().is_none());

    {
        let mut child1 = parent.child_state(0..source.len()).unwrap();
        assert!(
            scan_candidate(
                &mut child1,
                0,
                false,
                InlineTargetFallback::Reference,
                None,
                ScanRetention::None,
            )
            .is_none()
        );
    }
    assert!(parent.scan_limit_cache_if_init().is_none());

    {
        let mut child2 = parent.child_state(0..source.len()).unwrap();
        assert!(
            scan_candidate(
                &mut child2,
                0,
                false,
                InlineTargetFallback::Reference,
                None,
                ScanRetention::None,
            )
            .is_none()
        );
    }
    // Second sibling sees preflight_seen and builds the shared indexed cache.
    assert!(parent.scan_limit_cache_if_init().is_some());
}

#[test]
fn pair_probe_suffix_cache_keeps_custom_rules_linear() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::parser::inline::InlineRule;
    use crate::parser::inline::helpers::paired_span::{PairOptions, scan_inline};

    #[derive(Debug, Default)]
    struct CustomChecks(AtomicUsize);

    struct CustomOpaque;
    impl InlineRule for CustomOpaque {
        const MARKER: char = '!';

        fn check(state: &mut InlineState<'_>) -> Option<usize> {
            state
                .markdown_it()
                .ext
                .get::<CustomChecks>()
                .unwrap()
                .0
                .fetch_add(1, Ordering::Relaxed);
            state.remaining().starts_with("!}").then_some(2)
        }

        fn run(_state: &mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
            None
        }
    }

    let mut md = MarkdownIt::new();
    md.ext.insert(CustomChecks::default());
    md.inline.add_rule::<CustomOpaque>().before_all();

    let count = 256;
    let source = "«`a`!}".repeat(count);
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        &source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );
    let options = PairOptions::new("«", "}");
    for (offset, _) in source.match_indices('«') {
        assert!(scan_inline(&mut state, offset, &options).is_none());
    }
    let checks = md
        .ext
        .get::<CustomChecks>()
        .unwrap()
        .0
        .load(Ordering::Relaxed);
    assert!(
        checks <= 4 * count,
        "expected linear custom rule checks, got {checks} for {count} openers"
    );
}

#[test]
fn pair_probe_suffix_cache_isolates_link_depths() {
    use crate::parser::inline::InlineRule;
    use crate::parser::inline::helpers::paired_span::{PairOptions, scan_inline};

    // Skips `!}` whenever `in_link()` is true at `!`.
    struct OpaqueInLink;
    impl InlineRule for OpaqueInLink {
        const MARKER: char = '!';

        fn check(state: &mut InlineState<'_>) -> Option<usize> {
            (state.in_link() && state.remaining().starts_with("!}")).then_some(2)
        }

        fn run(_state: &mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
            None
        }
    }

    let mut md = MarkdownIt::new();
    crate::plugins::html::add(&mut md);
    md.inline.add_rule::<OpaqueInLink>().before_all();
    let options = PairOptions::new("«", "}");

    // At `</a>` (past `pos_min`, with empty `trailing_text`), both
    // `html_link_depth == 2` and `html_link_depth == 1` have `in_link() == true`,
    // but only depth 1 exits the link after `</a>` and exposes `}`.
    let source = format!("«{}«`a`</a>!}}", "x".repeat(64));
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        &source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );
    let offsets: Vec<usize> = source.match_indices('«').map(|(i, _)| i).collect();

    state.links.html_link_depth = 2;
    assert!(scan_inline(&mut state, offsets[0], &options).is_none());
    assert!(scan_inline(&mut state, offsets[1], &options).is_none());

    state.links.html_link_depth = 1;
    assert!(scan_inline(&mut state, offsets[1], &options).is_some());

    // Likewise, `markdown_link_depth == 1` (survives `</a>`) must not share a
    // cached failure with `html_link_depth == 1` (clears on `</a>`).
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        &source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );
    state.links.markdown_link_depth = 1;
    assert!(scan_inline(&mut state, offsets[0], &options).is_none());
    assert!(scan_inline(&mut state, offsets[1], &options).is_none());

    state.links.markdown_link_depth = 0;
    state.links.html_link_depth = 1;
    assert!(scan_inline(&mut state, offsets[1], &options).is_some());
}

#[test]
fn pair_probe_suffix_cache_respects_window_start_prev_char() {
    use crate::parser::inline::InlineRule;
    use crate::parser::inline::helpers::paired_span::{PairOptions, scan_inline};

    // Skips `!}` only when immediately preceded by `;` inside the pair body.
    struct OpaqueAfterSemicolon;
    impl InlineRule for OpaqueAfterSemicolon {
        const MARKER: char = '!';

        fn check(state: &mut InlineState<'_>) -> Option<usize> {
            (state.prev_char() == Some(';') && state.remaining().starts_with("!}")).then_some(2)
        }

        fn run(_state: &mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
            None
        }
    }

    let mut md = MarkdownIt::new();
    md.inline.add_rule::<OpaqueAfterSemicolon>().before_all();

    // Probes from `offsets[0]` and `offsets[1]` cross `offsets[2]` (`&amp;`) as
    // an opaque entity (leaving `trailing_text` empty and `prev_char() == Some(';')`),
    // so `offsets[1]` caches a failed suffix at `!`. Probing from `offsets[2]`
    // starts its window at `!` (`pos == pos_min`, `prev_char() == None`), so it
    // must not reuse that cached failure.
    let source = format!("&amp;{}&amp;`a`&amp;!}}", "x".repeat(64));
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        &source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );
    let options = PairOptions::new("&amp;", "}");
    let offsets: Vec<usize> = source.match_indices("&amp;").map(|(i, _)| i).collect();
    assert_eq!(offsets.len(), 3);

    assert!(scan_inline(&mut state, offsets[0], &options).is_none());
    assert!(scan_inline(&mut state, offsets[1], &options).is_none());
    assert!(scan_inline(&mut state, offsets[2], &options).is_some());
}

#[test]
fn outer_scan_can_reuse_a_retained_nested_candidate() {
    let md = MarkdownIt::new();
    let source = "[[x](inner)](outer)";
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );
    // A link inside the label prevents the outer link, but its boundary
    // remains useful when the dispatcher subsequently reaches that opener.
    assert!(
        scan_candidate(
            &mut state,
            0,
            false,
            InlineTargetFallback::Reference,
            None,
            ScanRetention::None,
        )
        .is_none()
    );
    assert!(
        !state
            .scan_limit_cache()
            .borrow()
            .link_scan
            .candidates
            .is_empty()
    );
    state.pos = 1;
    let candidate = scan_candidate(
        &mut state,
        0,
        false,
        InlineTargetFallback::Reference,
        None,
        ScanRetention::None,
    )
    .unwrap();
    assert!(matches!(
        candidate.target,
        LinkTarget::Inline { href: Some(href), .. } if href == "inner"
    ));
    assert_eq!(candidate.end, "[x](inner)".len());
}

#[test]
fn link_rule_flags_track_rule_mutations_and_dynamic_plugins() {
    use crate::plugin::PluginSpec;

    #[derive(Debug)]
    struct DummyLeaf;

    let mut md = MarkdownIt::empty();
    crate::plugins::cmark::block::paragraph::add(&mut md);

    // Compile before adding link/image rules.
    assert_eq!(
        md.inline.rules().link_rule_flags(),
        LinkRuleFlags {
            has_bracket_markers: false,
            has_bare_link: false,
            has_bang_link: false,
        }
    );

    // Adding a dynamic rule on `[` alone does not set `has_bracket_markers`
    // until a `]` rule is also present.
    PluginSpec::new("dyn-open")
        .inline_leaf::<DummyLeaf>()
        .marker('[')
        .parse(|_| None)
        .render_html(|_, _| {})
        .finish()
        .install(&mut md);
    assert_eq!(
        md.inline.rules().link_rule_flags(),
        LinkRuleFlags {
            has_bracket_markers: false,
            has_bare_link: false,
            has_bang_link: false,
        }
    );
    PluginSpec::new("dyn-close")
        .inline_leaf::<DummyLeaf>()
        .marker(']')
        .parse(|_| None)
        .render_html(|_, _| {})
        .finish()
        .install(&mut md);
    assert_eq!(
        md.inline.rules().link_rule_flags(),
        LinkRuleFlags {
            has_bracket_markers: true,
            has_bare_link: false,
            has_bang_link: false,
        }
    );

    // Adding links and images invalidates and updates cached flags.
    crate::plugins::cmark::inline::link::add(&mut md);
    assert_eq!(
        md.inline.rules().link_rule_flags(),
        LinkRuleFlags {
            has_bracket_markers: true,
            has_bare_link: true,
            has_bang_link: false,
        }
    );
    assert_eq!(
        md.render("[[a](inner)](outer)"),
        "<p>[<a href=\"inner\">a</a>](outer)</p>\n"
    );

    crate::plugins::cmark::inline::image::add(&mut md);
    assert_eq!(
        md.inline.rules().link_rule_flags(),
        LinkRuleFlags {
            has_bracket_markers: true,
            has_bare_link: true,
            has_bang_link: true,
        }
    );
    assert_eq!(
        md.render("[![alt](img)](outer)"),
        "<p><a href=\"outer\"><img src=\"img\" alt=\"alt\"></a></p>\n"
    );
    assert_eq!(
        md.render("![[a](inner)](img)"),
        "<p><img src=\"img\" alt=\"a\"></p>\n"
    );

    // Removing link or image rules invalidates cached flags and changes parsing.
    md.inline
        .remove_rule::<crate::parser::inline::helpers::full_link::LinkPrefixScanner<'!', true>>();
    assert_eq!(
        md.inline.rules().link_rule_flags(),
        LinkRuleFlags {
            has_bracket_markers: true,
            has_bare_link: true,
            has_bang_link: false,
        }
    );
    assert_eq!(
        md.render("[![alt](img)](outer)"),
        "<p>[!<a href=\"img\">alt</a>](outer)</p>\n"
    );

    md.inline
        .remove_rule::<crate::parser::inline::helpers::full_link::LinkScanner<false>>();
    crate::plugins::cmark::inline::image::add(&mut md);
    assert_eq!(
        md.inline.rules().link_rule_flags(),
        LinkRuleFlags {
            has_bracket_markers: true,
            has_bare_link: false,
            has_bang_link: true,
        }
    );
    // Without bare links, `[a](inner)` inside an image alt is literal brackets.
    assert_eq!(
        md.render("![[a](inner)](img)"),
        "<p><img src=\"img\" alt=\"[a](inner)\"></p>\n"
    );
}

#[test]
fn plain_close_distinguishes_closed_rejected_and_need_scan() {
    use std::cell::Cell;

    use crate::parser::inline::InlineRule;

    fn query(start: usize, retention: ScanRetention) -> CandidateQuery {
        CandidateQuery {
            start,
            depth: 0,
            ctx: ProbeContext {
                links: crate::parser::inline::state::LinkContext::default(),
                special_scan_disabled: false,
            },
            enable_nested: false,
            fallback: InlineTargetFallback::Reference,
            retention,
        }
    }

    let md = MarkdownIt::new();
    let env = ScanEnv::new(None);

    // 1. Direct `Closed`: plain label with no inner `(` or reference definitions.
    {
        let source = "[label](u)";
        let mut document = Document::new(Root::new());
        let mut state = InlineState::new(
            &mut document,
            source,
            0,
            source.len(),
            &md,
            md.inline.rules(),
            0,
            0,
        );
        let _ = state.scan_limit_cache();
        assert_eq!(
            env.try_plain_close(&mut state, query(0, ScanRetention::Full), false),
            PlainClose::Closed(6)
        );
        // With potential references, the same non-empty label must fall back to scanning.
        assert_eq!(
            env.try_plain_close(&mut state, query(0, ScanRetention::Full), true),
            PlainClose::NeedScan
        );
    }

    // 2. Direct `Rejected`: closing `]` lies outside the truncated window, so
    // `scan_candidate_inner` fails immediately without invoking `scan_label`.
    {
        let source = "[label](u)";
        let mut document = Document::new(Root::new());
        let mut state = InlineState::new(&mut document, source, 0, 6, &md, md.inline.rules(), 0, 0);
        let _ = state.scan_limit_cache();
        assert_eq!(
            env.try_plain_close(&mut state, query(0, ScanRetention::Full), false),
            PlainClose::Rejected
        );
        let outcome = env.scan_candidate_inner(&mut state, query(0, ScanRetention::Full), false);
        assert!(outcome.candidate.is_none());
        let shared = state.scan_limit_cache().borrow();
        assert!(shared.link_scan.labels.is_empty());
        assert!(shared.link_scan.failed_labels.is_empty());
    }

    // 3. `NeedScan` fallback: inner `(` or a non-plain rule marker requires
    // token-by-token scanning, which still runs plugin hooks.
    {
        let source = "[a(b)](u)";
        let mut document = Document::new(Root::new());
        let mut state = InlineState::new(
            &mut document,
            source,
            0,
            source.len(),
            &md,
            md.inline.rules(),
            0,
            0,
        );
        let _ = state.scan_limit_cache();
        assert_eq!(
            env.try_plain_close(&mut state, query(0, ScanRetention::Full), false),
            PlainClose::NeedScan
        );
    }

    thread_local! {
        static HOOK_CALLS: Cell<usize> = const { Cell::new(0) };
    }
    struct CountMarker;
    impl InlineRule for CountMarker {
        const MARKER: char = '@';

        fn check(_: &mut InlineState<'_>) -> Option<usize> {
            HOOK_CALLS.with(|calls| calls.set(calls.get() + 1));
            None
        }

        fn run(_: &mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
            None
        }
    }

    let mut md_with_hook = MarkdownIt::new();
    md_with_hook.inline.add_rule::<CountMarker>();
    let source = "[a@b](u)";
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        source,
        0,
        source.len(),
        &md_with_hook,
        md_with_hook.inline.rules(),
        0,
        0,
    );
    let _ = state.scan_limit_cache();
    HOOK_CALLS.with(|calls| calls.set(0));
    assert_eq!(
        env.try_plain_close(&mut state, query(0, ScanRetention::None), false),
        PlainClose::NeedScan
    );
    let outcome = env.scan_candidate_inner(&mut state, query(0, ScanRetention::None), false);
    assert!(outcome.candidate.is_some());
    assert_eq!(HOOK_CALLS.with(Cell::get), 1);
}

#[test]
fn label_cache_isolates_in_link_depth_at_same_link_level() {
    use crate::parser::inline::InlineRule;
    use crate::parser::inline::state::LinkContext;

    /// Consumes `@]` only when `in_link()` is true, hiding the closing `]`.
    struct HideCloseInLink;

    impl InlineRule for HideCloseInLink {
        const MARKER: char = '@';
        const NAMES: &'static [&'static str] = &["hide_close_in_link"];

        fn check(state: &mut InlineState<'_>) -> Option<usize> {
            (state.in_link() && state.remaining().starts_with("@]")).then_some(2)
        }

        fn run(_: &mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
            None
        }
    }

    let mut md = MarkdownIt::new();
    md.inline.add_rule::<HideCloseInLink>();
    let env = ScanEnv::new(None);
    let source = "[@](u)";
    let mut document = Document::new(Root::new());
    let mut state = InlineState::new(
        &mut document,
        source,
        0,
        source.len(),
        &md,
        md.inline.rules(),
        0,
        0,
    );

    // Populate the label cache with `link_level == 0`, `in_link() == false`.
    let outside = env.scan_candidate_abs(
        &mut state,
        CandidateQuery {
            start: 0,
            depth: 0,
            ctx: ProbeContext {
                links: LinkContext::default(),
                special_scan_disabled: false,
            },
            enable_nested: false,
            fallback: InlineTargetFallback::Reference,
            retention: ScanRetention::Full,
        },
    );
    assert!(outside.candidate.is_some());

    // Same `link_level == 0`, but `html_link_depth == 1` (`in_link() == true`):
    // must not reuse the cached close at index 2.
    let in_html_link = env.scan_candidate_abs(
        &mut state,
        CandidateQuery {
            start: 0,
            depth: 0,
            ctx: ProbeContext {
                links: LinkContext {
                    link_level: 0,
                    markdown_link_depth: 0,
                    html_link_depth: 1,
                },
                special_scan_disabled: false,
            },
            enable_nested: false,
            fallback: InlineTargetFallback::Reference,
            retention: ScanRetention::Full,
        },
    );
    assert!(in_html_link.candidate.is_none());

    // Same `link_level == 0` with `markdown_link_depth == 1` (`in_link() == true`).
    let in_md_link = env.scan_candidate_abs(
        &mut state,
        CandidateQuery {
            start: 0,
            depth: 0,
            ctx: ProbeContext {
                links: LinkContext {
                    link_level: 0,
                    markdown_link_depth: 1,
                    html_link_depth: 0,
                },
                special_scan_disabled: false,
            },
            enable_nested: false,
            fallback: InlineTargetFallback::Reference,
            retention: ScanRetention::Full,
        },
    );
    assert!(in_md_link.candidate.is_none());
}
