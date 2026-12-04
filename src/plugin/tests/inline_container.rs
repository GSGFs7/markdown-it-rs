use super::*;
use crate::MarkdownIt;

#[derive(Debug)]
struct Span;

fn span() -> PluginSpec {
    PluginSpec::new("span")
        .inline_container::<Span>("span")
        .marker('{')
        .parse(|cx| {
            let source = cx.source();
            if !source.starts_with('{') {
                return None;
            }
            let end = source.find('}')?;
            cx.part(1..end);
            cx.advance_bytes(end + 1);
            Some(Span)
        })
        .html_tag("span")
        .finish()
}

#[test]
fn configured_inline_container_parses_children_and_wraps_them() {
    let md = MarkdownIt::builder().plugin(span()).build();
    assert_eq!(
        md.render("前{ *雪* `x` }后"),
        "<p>前<span> <em>雪</em> <code>x</code> </span>后</p>\n"
    );
    // A failed match rolls back local consumption.
    assert_eq!(md.render("{unterminated"), "<p>{unterminated</p>\n");
}

#[test]
fn failed_inline_container_match_does_not_leave_child_nodes() {
    #[derive(Debug)]
    struct Reject;

    let reject = PluginSpec::new("reject")
        .inline_container::<Reject>("reject")
        .marker('{')
        .parse(|cx| {
            let source = cx.source();
            if !source.starts_with('{') {
                return None;
            }
            let end = source.find('}')?;
            if cx.source_slice(1..end)?.contains("no") {
                return None;
            }
            cx.part(1..end);
            cx.advance_bytes(end + 1);
            Some(Reject)
        })
        .html_tag("span")
        .finish();

    let with_plugin = MarkdownIt::builder().plugin(reject).build().parse("{no}");
    let baseline = MarkdownIt::builder().build().parse("{no}");
    assert_eq!(with_plugin.len(), baseline.len());
    assert_eq!(with_plugin.children(with_plugin.root()).len(), 1);
}

#[test]
fn configured_inline_container_can_render_children_in_callbacks() {
    #[derive(Debug)]
    struct Boxed(String);

    let boxed = PluginSpec::new("boxed")
        .inline_container::<Boxed>("boxed")
        .marker('[')
        .parse(|cx| {
            let source = cx.source();
            if !source.starts_with("[!") {
                return None;
            }
            let end = source.find("]")?;
            cx.part(2..end);
            cx.advance_bytes(end + 1);
            Some(Boxed("note".into()))
        })
        .render_html(|value, html| {
            let children = html.render_children();
            let mut element = html.element("span");
            element
                .class("box")
                .attr("data-kind", &value.0)
                .raw(children);
        })
        .render_text(|_, text| {
            text.write_str("[");
            text.render_children();
            text.write_str("]");
        })
        .finish();

    let md = MarkdownIt::builder().plugin(boxed).build();
    let document = md.parse("[!*雪*]");
    assert_eq!(
        md.render_document(&document, "html"),
        "<p><span class=\"box\" data-kind=\"note\"><em>雪</em></span></p>\n"
    );
    assert_eq!(md.render_document(&document, "text"), "[雪]\n");
}

#[test]
fn configured_inline_container_accepts_empty_child_range() {
    let md = MarkdownIt::builder().plugin(span()).build();
    assert_eq!(md.render("{}"), "<p><span></span></p>\n");
}

#[test]
fn inline_container_cursor_rejects_utf8_splits_and_out_of_bounds() {
    #[derive(Debug)]
    struct Bound;

    let bound = PluginSpec::new("bound")
        .inline_container::<Bound>("bound")
        .marker('{')
        .parse(|cx| {
            let source = cx.source();
            if !source.starts_with('{') {
                return None;
            }

            assert!(cx.advance_bytes(1));
            assert_eq!(cx.consumed_bytes(), 1);
            // Splitting the UTF-8 encoding of 雪 must fail without moving.
            assert!(!cx.advance_bytes(1));
            assert_eq!(cx.consumed_bytes(), 1);
            assert!(!cx.advance_bytes(usize::MAX));
            assert_eq!(cx.consumed_bytes(), 1);

            assert!(cx.advance_bytes('雪'.len_utf8()));
            assert!(cx.consume("}"));
            cx.part_at(1..4);
            Some(Bound)
        })
        .html_tag("span")
        .finish();

    let md = MarkdownIt::builder().plugin(bound).build();
    assert_eq!(md.render("{雪}"), "<p><span>雪</span></p>\n");
}

fn range_plugin(range: std::ops::Range<usize>) -> PluginSpec {
    PluginSpec::new("range")
        .inline_container::<Span>("range")
        .marker('{')
        .parse(move |cx| {
            let source = cx.source();
            if !source.starts_with('{') {
                return None;
            }
            cx.part_at(range.clone());
            cx.advance_bytes(1);
            Some(Span)
        })
        .html_tag("span")
        .finish()
}

#[test]
#[should_panic(expected = "invalid part range")]
fn inline_container_rejects_reversed_child_range() {
    MarkdownIt::builder()
        .plugin(range_plugin(std::ops::Range { start: 2, end: 1 }))
        .build()
        .render("{x}");
}

#[test]
#[should_panic(expected = "invalid part range")]
fn inline_container_rejects_out_of_bounds_child_range() {
    MarkdownIt::builder()
        .plugin(range_plugin(0..100))
        .build()
        .render("{x}");
}

#[test]
#[should_panic(expected = "invalid part range")]
fn inline_container_rejects_overflow_sized_child_range() {
    MarkdownIt::builder()
        .plugin(range_plugin(1..usize::MAX))
        .build()
        .render("{x}");
}

#[test]
#[should_panic(expected = "succeeded without consuming input")]
fn configured_inline_container_rejects_zero_length_success() {
    let empty = PluginSpec::new("empty")
        .inline_container::<Span>("empty")
        .marker('{')
        .parse(|cx| {
            cx.part_at(0..0);
            Some(Span)
        })
        .html_tag("span")
        .finish();

    MarkdownIt::builder().plugin(empty).build().render("{");
}

#[test]
fn inline_container_check_skips_child_source_during_link_scanning() {
    let md = MarkdownIt::builder().plugin(span()).build();
    // The `]` inside the container must not close the link label while the
    // link scanner probes the source.
    assert_eq!(
        md.render("[{a]b}](/url)"),
        "<p><a href=\"/url\"><span>a]b</span></a></p>\n"
    );
}

#[cfg(feature = "sourcemap")]
#[test]
fn container_html_exposes_original_source() {
    let plugin = PluginSpec::new("source-text")
        .inline_container::<Span>("source-text")
        .marker('{')
        .parse(|cx| {
            let source = cx.source();
            let end = source.find('}')?;
            cx.part(1..end);
            cx.advance_bytes(end + 1);
            Some(Span)
        })
        .render_html(|_, html| {
            let source = html.source_text().unwrap().to_owned();
            assert_eq!(source, "{雪}");
            html.text(source);
        })
        .finish();
    let md = MarkdownIt::builder().plugin(plugin).build();
    assert_eq!(md.render("前{雪}后"), "<p>前{雪}后</p>\n");
}

#[cfg(feature = "sourcemap")]
#[test]
fn inline_container_keeps_source_maps_of_container_and_children() {
    let document = MarkdownIt::builder()
        .plugin(span())
        .build()
        .parse("前{雪}后");
    let paragraph = document.children(document.root())[0];
    let container = document.children(paragraph)[1];
    let part = document.children(container)[0];
    let child = document.children(part)[0];
    assert!(document.value::<InlineContainerPart>(part).is_some());
    assert_eq!(
        document
            .node(container)
            .srcmap()
            .unwrap()
            .get_byte_offsets(),
        (3, 8)
    );
    assert_eq!(
        document.node(part).srcmap().unwrap().get_byte_offsets(),
        (4, 7)
    );
    assert_eq!(
        document.node(child).srcmap().unwrap().get_byte_offsets(),
        (4, 7)
    );
}

#[test]
fn inline_container_source_reference_survives_cursor_advance() {
    #[derive(Debug)]
    struct BorrowedSpan;

    let plugin = PluginSpec::new("borrowed")
        .inline_container::<BorrowedSpan>("borrowed")
        .marker('{')
        .parse(|cx| {
            let source = cx.source();
            if !cx.consume("{") {
                return None;
            }
            let end = source.find('}')?;
            if !cx.advance_bytes(end) {
                return None;
            }
            cx.part_at(1..end);
            Some(BorrowedSpan)
        })
        .html_tag("span")
        .finish();

    let md = MarkdownIt::builder().plugin(plugin).build();
    assert_eq!(md.render("{hi}"), "<p><span>hi</span></p>\n");
}
