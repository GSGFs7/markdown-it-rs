use std::sync::{Arc, Mutex};

use super::*;
use crate::links::LinkFormatter;
use crate::parser::inline::InlineRule;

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
