use markdown_it::MarkdownIt;
use markdown_it::document::NodeId;
use markdown_it::parser::inline::{InlineRule, InlineState};

#[derive(Debug)]
struct TestContainer;

struct ContainerRule;
impl InlineRule for ContainerRule {
    const MARKER: char = '{';

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let (source, document) = state.remaining_and_document();
        if !source.starts_with('{') {
            return None;
        }
        // Test-only brace grammar; this is not Markdown link-label probing.
        let mut depth = 0usize;
        let mut close = None;
        for (index, ch) in source.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close?;
        let node = document.create_node(TestContainer);
        let consumed = source[..close + 1].len();
        let children = state.parse_subrange(1..close)?;
        for child in children {
            state.document.push_child(node, child);
        }
        Some((Some(node), consumed))
    }
}

fn parser() -> MarkdownIt {
    let mut md = MarkdownIt::empty();
    markdown_it::plugins::cmark::block::paragraph::add(&mut md);
    markdown_it::plugins::cmark::inline::emphasis::add(&mut md);
    markdown_it::plugins::cmark::inline::backticks::add(&mut md);
    md.inline.add_rule::<ContainerRule>();
    md.add_renderer::<TestContainer, _>("html", ContainerRenderer);
    md
}

#[test]
fn custom_rule_parses_nested_children_without_losing_parent_text() {
    let md = parser();
    let document = md.parse("前{ 雪 {*x*} }尾 {}");
    assert_eq!(
        md.render_document(&document, "html"),
        "<p>前{ 雪 {<em>x</em>} }尾 {}</p>\n"
    );
}

#[test]
fn delimiters_and_negative_caches_do_not_leak_between_ranges() {
    let md = parser();
    for (source, expected) in [
        ("*a{*b*}c*", "<p><em>a{<em>b</em>}c</em></p>\n"),
        ("*a{b*}c", "<p>*a{b*}c</p>\n"),
        ("a{*b}c*", "<p>a{*b}c*</p>\n"),
        ("{`x} `y`", "<p>{`x} <code>y</code></p>\n"),
    ] {
        assert_eq!(md.render(source), expected, "{source}");
    }
}

#[test]
fn nesting_limit_stops_recursive_container_rules() {
    let mut md = parser();
    md.max_nesting = 2;
    let document = md.parse("{ {*x*} *y* }");
    assert_eq!(
        md.render_document(&document, "html"),
        "<p>{ {*x*} <em>y</em> }</p>\n"
    );
}

struct ContainerRenderer;
impl markdown_it::render::NodeRenderer<TestContainer> for ContainerRenderer {
    fn render(
        &self,
        node: &markdown_it::document::Node,
        _: &TestContainer,
        ctx: &mut markdown_it::render::RenderContext<'_>,
        out: &mut markdown_it::render::Writer,
    ) {
        out.write_str("{");
        ctx.render_children(node.id(), out);
        out.write_str("}");
    }
}

#[cfg(feature = "linkify")]
#[test]
fn core_linkify_processes_nested_subranges_without_reprocessing_links() {
    let mut md = parser();
    markdown_it::plugins::extra::linkify::add(&mut md);
    assert_eq!(
        md.render("{ a@b.co {*//example.org*} }"),
        "<p>{ <a href=\"mailto:a@b.co\">a@b.co</a> {<em><a href=\"//example.org\">//example.org</a></em>} }</p>\n"
    );
}

#[cfg(feature = "linkify")]
#[test]
fn linkify_respects_child_end_inside_a_prescanned_url() {
    let mut md = parser();
    markdown_it::plugins::extra::linkify::add(&mut md);
    assert_eq!(
        md.render("{ https://example.org/a}tail"),
        "<p>{ <a href=\"https://example.org/a\">https://example.org/a</a>}tail</p>\n"
    );
}

#[cfg(feature = "linkify")]
#[test]
fn core_linkify_ignores_subrange_nodes_discarded_by_the_parent_rule() {
    struct DiscardChildren;
    impl InlineRule for DiscardChildren {
        const MARKER: char = '{';
        fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
            let close = state.remaining().find('}')?;
            let children = state.parse_subrange(1..close)?;
            for child in children {
                state.document.discard_node(child);
            }
            let node = state
                .document
                .create_node(markdown_it::document::Text::new("gone"));
            Some((Some(node), close + 1))
        }
    }
    let mut md = parser();
    md.inline
        .add_rule::<DiscardChildren>()
        .before::<ContainerRule>();
    markdown_it::plugins::extra::linkify::add(&mut md);
    assert_eq!(md.render("{a@b.co}"), "<p>gone</p>\n");
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn deeply_nested_subrange_parses_and_renders_on_small_thread_stack() {
    const DEPTH: usize = 512;
    let source = format!("{}leaf{}", "{".repeat(DEPTH), "}".repeat(DEPTH));
    let expected = format!("<p>{source}</p>\n");
    let html = std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(move || {
            let mut md = parser();
            md.max_nesting = DEPTH as u32 + 16;
            md.render(&source)
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(html, expected);
}
