use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeValue};
use markdown_it::plugin::PluginSpec;
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

#[derive(Debug)]
struct Label(String);

struct LabelRenderer;

impl NodeRenderer<Label> for LabelRenderer {
    fn render(&self, _: &Node, value: &Label, _: &mut RenderContext<'_>, out: &mut Writer) {
        out.write_str(&value.0);
    }
}

struct Literal(&'static str);

impl<T: NodeValue> NodeRenderer<T> for Literal {
    fn render(&self, _: &Node, _: &T, _: &mut RenderContext<'_>, out: &mut Writer) {
        out.write_str(self.0);
    }
}

#[test]
fn inline_renderers_preserve_formats_and_override_in_registration_order() {
    for custom_last in [false, true] {
        // Register before the parser to verify that parser configuration keeps
        // every renderer, and mix shortcuts with the generic registration API.
        let leaf = PluginSpec::new("label")
            .inline_leaf::<Label>("label")
            .render_with("text", LabelRenderer)
            .marker('@')
            .parse(|cx| cx.consume("@").then(|| Label("<&>".into())));
        let leaf = if custom_last {
            leaf.render_html(|label, html| {
                html.text(&label.0);
            })
            .render_with("html", Literal("custom"))
        } else {
            leaf.render_with("html", Literal("custom"))
                .render_html(|label, html| {
                    html.text(&label.0);
                })
        };
        let mut md = MarkdownIt::builder().plugin(leaf.finish()).build();
        let document = md.parse("@");
        assert_eq!(
            md.render_document(&document, "html"),
            if custom_last {
                "<p>custom</p>\n"
            } else {
                "<p>&lt;&amp;&gt;</p>\n"
            }
        );
        assert_eq!(md.render_document(&document, "text"), "<&>\n");

        // The installed renderer is in the ordinary registry and can still be
        // replaced through the low-level API without affecting other formats.
        md.add_renderer::<Label, _>("html", Literal("replaced"));
        assert_eq!(md.render_document(&document, "html"), "<p>replaced</p>\n");
        assert_eq!(md.render_document(&document, "text"), "<&>\n");
    }
}

#[test]
fn leaf_can_register_only_a_non_html_renderer() {
    let plugin = PluginSpec::new("text-only")
        .inline_leaf::<Label>("label")
        .marker('@')
        .parse(|cx| cx.consume("@").then(|| Label("plain".into())))
        .render_text(|label, out| out.write_str(&label.0))
        .render_with(String::from("labels"), LabelRenderer)
        .finish();
    let md = MarkdownIt::builder().plugin(plugin).build();
    assert_eq!(md.render_document(&md.parse("@"), "text"), "plain\n");
    assert_eq!(md.render_document(&md.parse("@"), "labels"), "plain");
    assert!(!md.renderers.contains::<Label>("html"));
}

#[test]
fn inline_text_callback_keeps_captured_configuration_and_pair_children() {
    #[derive(Debug)]
    struct Mark;

    let prefix = String::from("label:");
    let plugin = PluginSpec::new("labels")
        .inline_leaf::<Label>("label")
        .render_text(move |label, out| {
            out.write_str(&prefix);
            out.write_str(&label.0);
        })
        .marker('@')
        .parse(|cx| cx.consume("@").then(|| Label("<&雪>".into())))
        .render_html(|label, html| {
            html.text(&label.0);
        })
        .finish()
        .inline_pair::<Mark>("mark")
        .delimiter::<'=', 2, true>()
        .value(|| Mark)
        .html_tag("mark")
        .finish();
    let md = MarkdownIt::builder().plugin(plugin).build();
    let document = md.parse("before ==@== after");
    assert_eq!(
        md.render_document(&document, "text"),
        "before label:<&雪> after\n"
    );
    assert_eq!(
        md.render_document(&document, "html"),
        "<p>before <mark>&lt;&amp;雪&gt;</mark> after</p>\n"
    );
}

#[test]
fn block_text_callback_separates_adjacent_blocks_without_duplicate_line_breaks() {
    for trailing_newline in [false, true] {
        let plugin = PluginSpec::new("notice")
            .block_leaf::<Label>("notice")
            .render_text(move |label, out| {
                out.write_str(&label.0);
                if trailing_newline {
                    out.write_char('\n');
                }
            })
            .parse(|cx| {
                let content = cx.line(0)?.strip_prefix("!!! ")?.to_owned();
                cx.advance_lines(1);
                Some(Label(content))
            })
            .finish();
        let md = MarkdownIt::builder().plugin(plugin).build();
        let document = md.parse("before\n\n!!! <&雪>\n!!! last\n\nafter");
        assert_eq!(
            md.render_document(&document, "text"),
            "before\n<&雪>\nlast\nafter\n"
        );
    }
}

#[test]
fn text_shortcuts_and_generic_renderers_follow_the_same_override_order() {
    for block in [false, true] {
        for custom_last in [false, true] {
            let plugin = if block {
                let leaf = PluginSpec::new("label")
                    .block_leaf::<Label>("label")
                    .parse(|cx| {
                        cx.advance_lines(1);
                        Some(Label("payload".into()))
                    });
                if custom_last {
                    leaf.render_text(|label, out| out.write_str(&label.0))
                        .render_with("text", Literal("custom"))
                        .finish()
                } else {
                    leaf.render_with("text", Literal("custom"))
                        .render_text(|label, out| out.write_str(&label.0))
                        .finish()
                }
            } else {
                let leaf = PluginSpec::new("label")
                    .inline_leaf::<Label>("label")
                    .marker('@')
                    .parse(|cx| cx.consume("@").then(|| Label("payload".into())));
                if custom_last {
                    leaf.render_text(|label, out| out.write_str(&label.0))
                        .render_with("text", Literal("custom"))
                        .finish()
                } else {
                    leaf.render_with("text", Literal("custom"))
                        .render_text(|label, out| out.write_str(&label.0))
                        .finish()
                }
            };
            let md = MarkdownIt::builder().plugin(plugin).build();
            let document = md.parse("@");
            let expected = match (block, custom_last) {
                (true, true) => "custom",
                (false, true) => "custom\n",
                (_, false) => "payload\n",
            };
            assert_eq!(md.render_document(&document, "text"), expected);
        }
    }
}

#[test]
fn block_custom_renderer_controls_output_without_automatic_line_breaks() {
    let leaf = PluginSpec::new("block")
        .block_leaf::<Label>("block")
        .render_with("html", Literal("first"))
        .render_with("text", LabelRenderer)
        .parse(|cx| {
            let content = cx.line(0)?.strip_prefix("!!! ")?.to_owned();
            cx.advance_lines(1);
            Some(Label(content))
        })
        .render_html(|label, html| {
            html.element("aside").text(&label.0);
        })
        .render_with("html", Literal("custom"))
        .finish();
    let md = MarkdownIt::builder().plugin(leaf).build();
    let document = md.parse("!!! payload");
    assert_eq!(md.render_document(&document, "html"), "custom");
    assert_eq!(md.render_document(&document, "text"), "payload");
}

struct PairRenderer;

#[derive(Debug, Default)]
struct Visits(usize);

impl NodeRenderer<Label> for PairRenderer {
    fn render(&self, node: &Node, value: &Label, cx: &mut RenderContext<'_>, out: &mut Writer) {
        let visits = cx.ext().get_or_insert_default::<Visits>();
        visits.0 += 1;
        // Render state is new for each render, while the document, node
        // attributes, payload and active format are passed through unchanged.
        assert_eq!(visits.0, 1);
        assert_eq!(
            cx.document().node(node.id()).cast::<Label>().unwrap().0,
            value.0
        );
        if cx.format() == "html" {
            out.write_str("<span class=\"");
            out.write_str(&markdown_it::render::escape_html(&value.0));
            out.write_str("\" data-id=\"");
            out.write_str(&markdown_it::render::escape_html(&node.attrs()[0].1));
            out.write_str("\">");
            cx.render_children(node.id(), out);
            out.write_str("</span>");
        } else {
            out.write_str("[");
            cx.render_children(node.id(), out);
            out.write_str("]");
        }
    }
}

#[test]
fn pair_renderer_receives_payload_node_context_and_children_in_each_format() {
    let plugin = PluginSpec::new("spoiler")
        .inline_pair::<Label>("spoiler")
        .render_with("text", PairRenderer)
        .value(|| Label("spoiler&more".into()))
        .delimiter::<'=', 2, true>()
        .html_tag("mark")
        .render_with("html", PairRenderer)
        .finish();
    let md = MarkdownIt::builder().plugin(plugin).build();
    let mut document = md.parse("==secret **bold**==");
    let paragraph = document.children(document.root())[0];
    let pair = document.children(paragraph)[0];
    document
        .node_mut(pair)
        .attrs_mut()
        .push(("data-id".into(), "n&1".into()));

    assert_eq!(
        md.render_document(&document, "html"),
        "<p><span class=\"spoiler&amp;more\" data-id=\"n&amp;1\">secret <strong>bold</strong></span></p>\n"
    );
    assert_eq!(md.render_document(&document, "text"), "[secret bold]\n");
}

#[test]
fn pair_html_tag_can_replace_a_custom_html_renderer_and_keep_other_formats() {
    let plugin = PluginSpec::new("pair")
        .inline_pair::<Label>("pair")
        .delimiter::<'=', 2, true>()
        .value(|| Label("unused".into()))
        .render_with("html", Literal("old"))
        .render_with("text", Literal("plain"))
        .html_tag("mark")
        .finish();
    let md = MarkdownIt::builder().plugin(plugin).build();
    let document = md.parse("==content==");
    assert_eq!(
        md.render_document(&document, "html"),
        "<p><mark>content</mark></p>\n"
    );
    assert_eq!(md.render_document(&document, "text"), "plain\n");
}

#[test]
fn builtin_renderer_override_affects_only_target_type_and_format() {
    use markdown_it::plugins::cmark::block::paragraph::Paragraph;

    struct DivParagraph;
    impl NodeRenderer<Paragraph> for DivParagraph {
        fn render(&self, node: &Node, _: &Paragraph, cx: &mut RenderContext<'_>, out: &mut Writer) {
            cx.cr(out);
            out.write_str("<div class=\"p\">");
            cx.render_children(node.id(), out);
            out.write_str("</div>");
            cx.cr(out);
        }
    }

    let mut md = MarkdownIt::new();
    let document = md.parse("hello **world**");
    assert_eq!(
        md.render_document(&document, "html"),
        "<p>hello <strong>world</strong></p>\n"
    );
    assert_eq!(md.render_document(&document, "text"), "hello world\n");

    // Replacing a built-in HTML renderer returns true and leaves other formats
    // and payload types untouched.
    assert!(md.add_renderer::<Paragraph, _>("html", DivParagraph));
    assert_eq!(
        md.render_document(&document, "html"),
        "<div class=\"p\">hello <strong>world</strong></div>\n"
    );
    assert_eq!(md.render_document(&document, "text"), "hello world\n");
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn deeply_nested_document_renders_on_a_small_thread_stack() {
    use markdown_it::document::{Document, Root, Text};
    use markdown_it::plugins::cmark::inline::emphasis::Em;

    const DEPTH: usize = 1024;
    let mut document = Document::new("text", Root::new("text"));
    let mut child = document.create_node(Text::new("text"));
    for _ in 0..DEPTH {
        let parent = document.create_node(Em { marker: '*' });
        document.push_child(parent, child);
        child = parent;
    }
    document.push_child(document.root(), child);

    let html = std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(move || MarkdownIt::new().render_document(&document, "html"))
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(html, "<em>".repeat(DEPTH) + "text" + &"</em>".repeat(DEPTH));
}
