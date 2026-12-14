// Run the plugin authoring suite as part of this package's integration tests.
#[path = "../../examples/plugin-authoring/src/lib.rs"]
mod example;

use markdown_it::MarkdownIt;
use markdown_it::plugin::PluginSpec;

#[derive(Debug)]
struct Mark;

#[test]
#[should_panic(expected = "highlight:mark: inline_leaf builder requires parse()")]
fn inline_leaf_requires_parse() {
    PluginSpec::new("highlight")
        .inline_leaf::<Mark>()
        .name("mark")
        .render_html(|_, _| {})
        .finish();
}

#[test]
#[should_panic(expected = "highlight: inline_leaf builder requires at least one renderer")]
fn inline_leaf_requires_renderer() {
    PluginSpec::new("highlight")
        .inline_leaf::<Mark>()
        .parse(|_| None)
        .finish();
}

#[test]
#[should_panic(expected = "highlight:mark: block_leaf builder requires parse()")]
fn block_leaf_requires_parse() {
    PluginSpec::new("highlight")
        .block_leaf::<Mark>()
        .name("mark")
        .render_html(|_, _| {})
        .finish();
}

#[test]
#[should_panic(expected = "highlight: block_leaf builder requires at least one renderer")]
fn block_leaf_requires_renderer() {
    PluginSpec::new("highlight")
        .block_leaf::<Mark>()
        .parse(|_| None)
        .finish();
}

#[test]
#[should_panic(expected = "highlight:mark: inline_container builder requires parse()")]
fn inline_container_requires_parse() {
    PluginSpec::new("highlight")
        .inline_container::<Mark>()
        .name("mark")
        .render_html(|_, _| {})
        .finish();
}

#[test]
#[should_panic(expected = "highlight: inline_container builder requires at least one renderer")]
fn inline_container_requires_renderer() {
    PluginSpec::new("highlight")
        .inline_container::<Mark>()
        .parse(|_| None)
        .finish();
}

#[test]
#[should_panic(expected = "highlight:mark: block_container builder requires parse()")]
fn block_container_requires_parse() {
    PluginSpec::new("highlight")
        .block_container::<Mark>()
        .name("mark")
        .render_html(|_, _| {})
        .finish();
}

#[test]
#[should_panic(expected = "highlight: block_container builder requires at least one renderer")]
fn block_container_requires_renderer() {
    PluginSpec::new("highlight")
        .block_container::<Mark>()
        .parse(|_| None)
        .finish();
}

#[test]
#[should_panic(expected = "highlight:mark: inline_pair builder requires delimiter()")]
fn inline_pair_requires_delimiter() {
    PluginSpec::new("highlight")
        .inline_pair::<Mark>()
        .name("mark")
        .value(|| Mark)
        .render_html(|_, _| {})
        .finish();
}

#[test]
#[should_panic(expected = "highlight:mark: inline_pair builder requires value()")]
fn inline_pair_requires_value() {
    PluginSpec::new("highlight")
        .inline_pair::<Mark>()
        .name("mark")
        .delimiter::<'=', 2, true>()
        .render_html(|_, _| {})
        .finish();
}

#[test]
#[should_panic(expected = "highlight: inline_pair builder requires at least one renderer")]
fn inline_pair_requires_renderer() {
    PluginSpec::new("highlight")
        .inline_pair::<Mark>()
        .delimiter::<'=', 2, true>()
        .value(|| Mark)
        .finish();
}

#[test]
fn pair_can_select_renderer_conditionally() {
    for tag in ["mark", "strong"] {
        let mut pair = PluginSpec::new("highlight")
            .inline_pair::<Mark>()
            .delimiter::<'=', 2, true>()
            .value(|| Mark);
        if tag == "mark" {
            pair = pair.html_tag("mark");
        } else {
            pair = pair.html_tag("strong");
        }
        let md = MarkdownIt::builder().plugin(pair.finish()).build();
        assert_eq!(md.render("==x=="), format!("<p><{tag}>x</{tag}></p>\n"));
    }
}

#[test]
fn pair_can_configure_renderer_before_value_and_delimiter() {
    let plugin = PluginSpec::new("highlight")
        .inline_pair::<Mark>()
        .html_tag("mark")
        .value(|| Mark)
        .delimiter::<'=', 2, true>()
        .finish();
    let md = MarkdownIt::builder().plugin(plugin).build();
    assert_eq!(md.render("==x=="), "<p><mark>x</mark></p>\n");
}

#[test]
fn builders_allow_ast_only_without_renderers() {
    let plugin = PluginSpec::new("ast_only_suite")
        .inline_leaf::<Mark>()
        .name("il")
        .parse(|_| None)
        .ast_only()
        .finish()
        .block_leaf::<Mark>()
        .name("bl")
        .parse(|_| None)
        .ast_only()
        .finish()
        .inline_container::<Mark>()
        .name("ic")
        .parse(|_| None)
        .ast_only()
        .finish()
        .block_container::<Mark>()
        .name("bc")
        .parse(|_| None)
        .ast_only()
        .finish()
        .inline_pair::<Mark>()
        .name("ip")
        .delimiter::<'=', 2, true>()
        .value(|| Mark)
        .ast_only()
        .finish();

    let md = MarkdownIt::builder().plugin(plugin).build();
    let doc = md.parse("==hello==");
    let found_mark = doc.subtree(doc.root()).any(|node| node.is::<Mark>());
    assert!(found_mark);
}
