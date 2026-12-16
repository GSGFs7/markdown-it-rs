use super::*;
use crate::MarkdownIt;

#[derive(Debug)]
struct Notice(String);

fn notice(interrupts_paragraph: bool) -> PluginSpec {
    PluginSpec::new("notice")
        .block_leaf::<Notice>()
        .interrupts_paragraph(interrupts_paragraph)
        .parse(|cx| {
            let text = cx.line(0)?.strip_prefix("!!! ")?.to_owned();
            cx.advance_lines(1);
            Some(Notice(text))
        })
        .render_html(|notice, html| {
            html.element("aside").class("notice").text(&notice.0);
        })
        .finish()
}

#[test]
fn configured_block_leaf_parses_and_renders() {
    let md = MarkdownIt::builder().plugin(notice(false)).build();
    assert_eq!(
        md.render("before\n\n!!! hello\nafter"),
        "<p>before</p>\n<aside class=\"notice\">hello</aside>\n<p>after</p>\n"
    );
    assert_eq!(
        md.render("!!! hello"),
        "<aside class=\"notice\">hello</aside>\n"
    );
}

#[test]
fn configured_block_leaf_interrupts_paragraph_only_when_enabled() {
    let without = MarkdownIt::builder().plugin(notice(false)).build();
    assert_eq!(
        without.render("before\n!!! hello"),
        "<p>before\n!!! hello</p>\n"
    );

    let with = MarkdownIt::builder().plugin(notice(true)).build();
    assert_eq!(
        with.render("before\n!!! hello"),
        "<p>before</p>\n<aside class=\"notice\">hello</aside>\n"
    );
}

#[test]
fn configured_block_leaf_can_consume_multiple_lines() {
    #[derive(Debug)]
    struct Fence(String);

    let fence = PluginSpec::new("fence")
        .block_leaf::<Fence>()
        .parse(|cx| {
            if cx.line(0)? != "%%" {
                return None;
            }
            let mut body = Vec::new();
            let mut lines = 1;
            while let Some(line) = cx.line(lines) {
                if line == "%%" {
                    cx.advance_lines(lines + 1);
                    return Some(Fence(body.join("\n")));
                }
                body.push(line);
                lines += 1;
            }
            None
        })
        .render_html(|fence, html| {
            html.element("pre").text(&fence.0);
        })
        .finish();

    let md = MarkdownIt::builder().plugin(fence).build();
    assert_eq!(
        md.render("%%\nhello\nworld\n%%\nafter"),
        "<pre>hello\nworld</pre>\n<p>after</p>\n"
    );
    assert_eq!(md.render("%%\nunterminated"), "<p>%%\nunterminated</p>\n");

    // A multi-line leaf must not consume outdented lines inside a list item.
    assert_eq!(
        md.render("- %%\n  inside\n\noutside\n%%"),
        "<ul>\n<li>%%\ninside</li>\n</ul>\n<p>outside\n%%</p>\n"
    );
}

#[test]
fn configured_block_leaf_check_rejects_indented_code_like_builtin_rules() {
    let source = "> before\n    !!! hello";
    let plain = MarkdownIt::builder().build();
    let with_notice = MarkdownIt::builder().plugin(notice(true)).build();

    // The indented line is a lazy paragraph continuation, not a notice that
    // ends the blockquote.
    assert_eq!(with_notice.render(source), plain.render(source));
}

#[test]
#[cfg_attr(
    debug_assertions,
    should_panic(
        expected = "block plugin rule \"empty\" succeeded without consuming input\n  at line 1\n  source: \"\\nanything\""
    )
)]
#[cfg_attr(
    not(debug_assertions),
    should_panic(expected = "block plugin rule \"empty\" succeeded without consuming input")
)]
fn configured_block_leaf_rejects_zero_line_success() {
    let leaf = PluginSpec::new("empty")
        .block_leaf::<Notice>()
        .parse(|_| Some(Notice("empty".into())))
        .render_html(|_, html| {
            html.text("empty");
        })
        .finish();

    MarkdownIt::builder()
        .plugin(leaf)
        .build()
        .render("\nanything");
}

#[test]
fn block_leaf_can_read_parser_configuration() {
    #[derive(Debug)]
    struct Leaf;

    let plugin = PluginSpec::new("config-block")
        .block_leaf::<Leaf>()
        .parse(|cx| {
            assert_eq!(cx.markdown_it().max_nesting, 7);
            if cx.line(0)? != "%%%" {
                return None;
            }
            cx.advance_lines(1);
            Some(Leaf)
        })
        .render_html(|_, html| {
            html.element("div").text("leaf");
        })
        .finish();

    let md = MarkdownIt::builder()
        .plugin(PluginSpec::custom("configure", |md| md.max_nesting = 7))
        .plugin(plugin)
        .build();
    assert_eq!(md.render("%%%"), "<div>leaf</div>\n");
}

#[derive(Debug)]
#[allow(dead_code)]
struct Admonition(String);

fn admonition(interrupts_paragraph: bool) -> PluginSpec {
    PluginSpec::new("admonition")
        .block_container::<Admonition>()
        .interrupts_paragraph(interrupts_paragraph)
        .parse(|cx| {
            let title = cx.line(0)?.strip_prefix(":::")?.trim().to_owned();
            if let Some(close) =
                (1..cx.remaining_lines()).find(|&line| cx.line(line) == Some(":::"))
            {
                cx.closed_at(close);
            } else {
                cx.body_until(cx.remaining_lines());
            }
            Some(Admonition(title))
        })
        .html_tag("div")
        .finish()
}

#[test]
fn configured_block_container_parses_body_as_blocks() {
    let md = MarkdownIt::builder().plugin(admonition(false)).build();
    assert_eq!(
        md.render("::: note\nbody *here*\n:::"),
        "<div>\n<p>body <em>here</em></p>\n</div>\n"
    );
}

#[test]
fn configured_block_container_accepts_nested_blocks_and_following_content() {
    let md = MarkdownIt::builder().plugin(admonition(false)).build();
    let html = md.render("::: note\n- one\n- two\n\n> quote\n\n```\ncode\n```\n:::\nafter");

    assert!(html.contains("<div>"));
    assert!(html.contains("<ul>"));
    assert!(html.contains("<blockquote>"));
    assert!(html.contains("<pre><code>code\n</code></pre>"));
    assert!(html.ends_with("</div>\n<p>after</p>\n"));
}

#[test]
fn configured_block_container_supports_unclosed_body() {
    let md = MarkdownIt::builder().plugin(admonition(false)).build();
    assert_eq!(
        md.render("::: note\nbody\nlast"),
        "<div>\n<p>body\nlast</p>\n</div>\n"
    );
}

#[test]
fn configured_block_container_works_inside_list_items() {
    let md = MarkdownIt::builder().plugin(admonition(false)).build();
    let html = md.render("- ::: note\n  body\n  :::\n\nafter");

    assert!(html.contains("<li>"));
    assert!(html.contains("<div>\n<p>body</p>\n</div>"));
    assert!(html.ends_with("<p>after</p>\n"));
}

#[test]
fn configured_block_container_interrupts_paragraph_only_when_enabled() {
    let without = MarkdownIt::builder().plugin(admonition(false)).build();
    assert_eq!(
        without.render("before\n::: note\nbody\n:::"),
        "<p>before\n::: note\nbody\n:::</p>\n"
    );

    let with = MarkdownIt::builder().plugin(admonition(true)).build();
    assert_eq!(
        with.render("before\n::: note\nbody\n:::"),
        "<p>before</p>\n<div>\n<p>body</p>\n</div>\n"
    );
}

#[test]
fn configured_block_container_strips_content_indent() {
    #[derive(Debug)]
    struct Indented;

    let container = PluginSpec::new("indented")
        .block_container::<Indented>()
        .parse(|cx| {
            if cx.line(0)? != "%%%" {
                return None;
            }
            let close = (1..cx.remaining_lines()).find(|&line| cx.line(line) == Some("%%%"))?;
            cx.closed_at(close).content_indent(2);
            Some(Indented)
        })
        .html_tag("div")
        .finish();

    let md = MarkdownIt::builder().plugin(container).build();
    assert_eq!(
        md.render("%%%\n    body\n%%%"),
        "<div>\n<p>body</p>\n</div>\n"
    );
    // A body line with less indentation must still be parsed rather than be
    // silently swallowed when nested tokenization sees an outdent.
    assert_eq!(md.render("%%%\nbody\n%%%"), "<div>\n<p>body</p>\n</div>\n");
}

#[test]
fn block_container_and_leaf_share_installation_order() {
    #[derive(Debug)]
    struct First;
    #[derive(Debug)]
    struct Second;

    let first = PluginSpec::new("first")
        .block_container::<First>()
        .parse(|cx| cx.line(0)?.starts_with("!!").then_some(First))
        .render_html(|_, html| {
            html.element("p").class("first").text("first");
        })
        .finish();

    let second = PluginSpec::new("second")
        .block_container::<Second>()
        .parse(|cx| cx.line(0)?.starts_with("!!").then_some(Second))
        .render_html(|_, html| {
            html.element("p").class("second").text("second");
        })
        .finish();

    let md = MarkdownIt::builder().plugin(first).plugin(second).build();
    assert_eq!(md.render("!! marker"), "<p class=\"first\">first</p>\n");
}

#[test]
#[cfg_attr(
    debug_assertions,
    should_panic(
        expected = "block container rule \"cross-outdent\" consumed past the source window\n  at line 0\n  source: \"- %%%\\n  body\\n\\noutside\\nlast\""
    )
)]
#[cfg_attr(
    not(debug_assertions),
    should_panic(
        expected = "block container rule \"cross-outdent\" consumed past the source window"
    )
)]
fn configured_block_container_rejects_layout_past_outdent_window() {
    #[derive(Debug)]
    struct CrossOutdent;

    let container = PluginSpec::new("cross-outdent")
        .block_container::<CrossOutdent>()
        .parse(|cx| {
            if cx.line(0)? != "%%%" {
                return None;
            }
            // The block window inside the list item ends before `outside`.
            // These line counts would pass against state.line_max but cross the
            // outdent and swallow the following blocks.
            cx.body_lines(3);
            Some(CrossOutdent)
        })
        .html_tag("div")
        .finish();

    MarkdownIt::builder()
        .plugin(container)
        .build()
        .render("- %%%\n  body\n\noutside\nlast");
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(
    expected = "block container rule \"overflow\" line counts overflowed\n  at line 0\n  source: \"%%%\""
)]
fn block_container_reports_overflow_at_opening_line() {
    let container = PluginSpec::new("overflow")
        .block_container::<Notice>()
        .parse(|cx| {
            cx.open_lines(1).body_lines(usize::MAX);
            Some(Notice("bad".into()))
        })
        .html_tag("div")
        .finish();
    MarkdownIt::builder()
        .plugin(container)
        .build()
        .render("%%%");
}

#[test]
#[should_panic(expected = "must consume at least one opening line")]
fn configured_block_container_rejects_zero_opening_lines() {
    #[derive(Debug)]
    struct Empty;

    let container = PluginSpec::new("empty")
        .block_container::<Empty>()
        .parse(|cx| {
            cx.body_lines(1).open_lines(0);
            Some(Empty)
        })
        .html_tag("div")
        .finish();

    MarkdownIt::builder()
        .plugin(container)
        .build()
        .render("anything");
}

#[test]
fn failed_block_container_match_discards_recorded_layout() {
    #[derive(Debug)]
    struct Reject;

    let container = PluginSpec::new("reject")
        .block_container::<Reject>()
        .parse(|cx| {
            if cx.line(0)? != "%%%" {
                return None;
            }
            cx.body_lines(1).close_lines(1);
            None
        })
        .html_tag("div")
        .finish();

    let md = MarkdownIt::builder().plugin(container).build();
    assert_eq!(md.render("%%%\nbody\n%%%"), "<p>%%%\nbody\n%%%</p>\n");
}
