use super::*;
use crate::parser::inline::helpers::full_link::target::parse_link_title;

fn parse_inline_link_target(
    md: &MarkdownIt,
    source: &str,
    start: usize,
    max: usize,
) -> Option<InlineLinkTarget> {
    scan_inline_link_target(md, source, start, max).0
}

fn parse_target(source: &str) -> Option<InlineLinkTarget> {
    let md = MarkdownIt::empty();
    if !source.starts_with('(') {
        return None;
    }
    let pos = skip_link_spaces(source, 1, source.len());
    parse_inline_link_target(&md, source, pos, source.len())
}

#[test]
fn parses_empty_destination() {
    let source = "()";
    let target = parse_target(source).unwrap();
    assert_eq!(target.href.as_deref(), Some(""));
    assert_eq!(target.title, None);
    assert_eq!(target.end, source.len());
}

#[test]
fn missing_target_content_respects_the_parse_window() {
    let md = MarkdownIt::empty();
    let source = "雪( \t\n/url)";
    let start = "雪".len();
    for max in start + 1..=source.find('/').unwrap() {
        let target_start = skip_link_spaces(source, start + 1, max);
        assert!(parse_inline_link_target(&md, source, target_start, max).is_none());
    }
    let target_start = skip_link_spaces(source, start + 1, source.len());
    let target = parse_inline_link_target(&md, source, target_start, source.len()).unwrap();
    assert_eq!(target.href.as_deref(), Some("/url"));
}

#[test]
fn parses_angle_destination_and_single_quoted_title() {
    let source = "(<a> 't')";
    let target = parse_target(source).unwrap();
    assert_eq!(target.href.as_deref(), Some("a"));
    assert_eq!(target.title.as_deref(), Some("t"));
    assert_eq!(target.end, source.len());
}

#[test]
fn inline_title_requires_whitespace_after_destination() {
    for title in ["\"title\"", "'title'", "(title)"] {
        assert!(parse_target(&format!("(<url>{title})")).is_none());
        for whitespace in [" ", "\t", "\n"] {
            let source = format!("(<url>{whitespace}{title})");
            let target = parse_target(&source).unwrap();
            assert_eq!(target.href.as_deref(), Some("url"));
            assert_eq!(target.title.as_deref(), Some("title"));
            assert_eq!(target.end, source.len());
        }
    }
}

#[test]
fn parses_escaped_parentheses_in_destination() {
    let source = r"(foo\)bar)";
    let target = parse_target(source).unwrap();
    assert_eq!(target.href.as_deref(), Some("foo)bar"));
    assert_eq!(target.end, source.len());

    let source = r"(foo\(bar)";
    let target = parse_target(source).unwrap();
    assert_eq!(target.href.as_deref(), Some("foo(bar"));
    assert_eq!(target.end, source.len());
}

#[test]
fn rejects_unclosed_destination() {
    assert!(parse_target("(/url").is_none());
    assert!(parse_target("(<a").is_none());
}

#[test]
fn rejects_unclosed_title() {
    assert!(parse_target(r#"(/url "title)"#).is_none());
    assert!(parse_target("(/url 'title)").is_none());
}

#[test]
fn rejects_javascript_protocol() {
    assert!(parse_target("(javascript:alert(1))").is_none());
    assert!(parse_target("(JAVASCRIPT:alert(1))").is_none());
}

#[test]
fn inline_target_respects_byte_range() {
    let md = MarkdownIt::empty();
    let source = "雪(/url \"title\")雨";
    let start = "雪".len();
    let max = source.len() - "雨".len();
    let target_start = skip_link_spaces(source, start + 1, max);
    let target = parse_inline_link_target(&md, source, target_start, max).unwrap();
    assert_eq!(target.href.as_deref(), Some("/url"));
    assert_eq!(target.title.as_deref(), Some("title"));
    assert_eq!(target.end, max);
    assert!(parse_inline_link_target(&md, source, target_start, max - 1).is_none());
}

#[test]
fn destination_boundaries_and_unescaping() {
    for (input, consumed, expected) in [
        ("雪/🦀)rest", "雪/🦀", "雪/🦀"),
        (r"雪\🦀)x", r"雪\🦀", r"雪\🦀"),
        (r"<雪\🦀\>a>rest", r"<雪\🦀\>a>", r"雪\🦀>a"),
        ("a&amp;b\tc", "a&amp;b", "a&b"),
        ("<a&amp;b>", "<a&amp;b>", "a&b"),
        ("a\u{7f}b", "a", "a"),
        ("a\\\tb)", "a\\\tb", "a\\\tb"),
        ("a\\ b", "a\\", "a\\"),
        ("a\\", "a\\", "a\\"),
        (r"a(b\)c))", r"a(b\)c)", "a(b)c)"),
    ] {
        let source = format!("前{input}後");
        let start = "前".len();
        let result = parse_link_destination_cow(&source, start, start + input.len()).unwrap();
        assert_eq!(result.pos, start + consumed.len(), "{input}");
        assert_eq!(result.str, expected, "{input}");
    }

    for input in ["<a\\", "<a\\>", "<a\nb>", "<a<b>", "(a"] {
        assert!(parse_link_destination_cow(input, 0, input.len()).is_none());
    }
    for depth in [32, 33] {
        let input = format!("{}雪{}", "(".repeat(depth), ")".repeat(depth));
        assert_eq!(
            parse_link_destination_cow(&input, 0, input.len()).is_some(),
            depth == 32
        );
    }
}

#[test]
fn title_boundaries_and_unescaping() {
    for (input, consumed, expected) in [
        (r#""雪/🦀"rest"#, r#""雪/🦀""#, "雪/🦀"),
        (r#""雪\🦀\"a"rest"#, r#""雪\🦀\"a""#, r#"雪\🦀"a"#),
        (r#"'a&amp;b\nc'rest"#, r#"'a&amp;b\nc'"#, r"a&b\nc"),
        ("(a\\(b\\))rest", "(a\\(b\\))", "a(b)"),
        ("\"a\nb\"rest", "\"a\nb\"", "a\nb"),
        ("\"\"rest", "\"\"", ""),
    ] {
        let source = format!("前{input}後");
        let start = "前".len();
        let result = parse_link_title(&source, start, start + input.len()).unwrap();
        assert_eq!(result.pos, start + consumed.len(), "{input}");
        assert_eq!(result.str, expected, "{input}");
    }

    for input in ["", "a", "\"a\\", "\"a\\\"", "(a(b))", "'a"] {
        assert!(parse_link_title(input, 0, input.len()).is_none(), "{input}");
    }
}
