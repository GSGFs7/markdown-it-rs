use super::*;
use crate::MarkdownIt;

#[test]
fn installs_inline_leaf_and_renderer() {
    let md = MarkdownIt::builder().plugin(Word::plugin()).build();
    assert_eq!(
        md.render("say @hello!"),
        "<p>say <span class=\"word\">hello</span>!</p>\n"
    );
}

#[test]
fn same_local_inline_name_in_child_plugins_has_independent_ordering() {
    use crate::parser::inline::{InlineRule, InlineState};

    #[derive(Debug)]
    struct Leaf;
    #[derive(Debug)]
    struct Container;
    struct Late;
    impl InlineRule for Late {
        const MARKER: char = '@';
        fn run(_: &mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
            None
        }
    }

    for container_first in [false, true] {
        let leaf = PluginSpec::new("leaf")
            .inline_leaf::<Leaf>("run")
            .marker('@')
            .parse(|cx| cx.consume("@").then_some(Leaf))
            .render_html(|_, html| {
                html.text("leaf");
            })
            .finish();
        let container = PluginSpec::new("container")
            .inline_container::<Container>("run")
            .marker('@')
            .parse(|cx| {
                if !cx.consume("@") {
                    return None;
                }
                cx.part_at(1..1);
                Some(Container)
            })
            .html_tag("span")
            .finish();
        let (group, delayed, before, after) = if container_first {
            (
                PluginSpec::new("group").with(container).with(leaf),
                "container",
                "<p><span></span></p>\n",
                "<p>leaf</p>\n",
            )
        } else {
            (
                PluginSpec::new("group").with(leaf).with(container),
                "leaf",
                "<p>leaf</p>\n",
                "<p><span></span></p>\n",
            )
        };
        let mut md = MarkdownIt::builder().plugin(group).build();
        assert_eq!(md.render("@"), before);

        // Internal test of registration isolation, not a public named-ordering
        // API. Only the selected plugin is delayed; its sibling can now win.
        md.inline
            .add_rule::<Late>()
            .before_mark(crate::plugin::identity::rule_mark("inline", delayed, "run"));
        assert_eq!(md.render("@"), after);
    }
}

#[test]
#[should_panic(expected = "was added more than once")]
fn local_rule_names_are_unique_across_syntax_and_transforms() {
    #[derive(Debug)]
    struct Item;
    let plugin = PluginSpec::new("duplicate")
        .inline_leaf::<Item>("run")
        .parse(|_| None)
        .render_text(|_, _| {})
        .finish()
        .transform("run", |_, _| {});
    MarkdownIt::builder().plugin(plugin).build();
}

#[test]
#[should_panic(expected = "was added more than once")]
fn same_name_plugin_merge_shares_the_local_rule_namespace() {
    #[derive(Debug)]
    struct Item;
    let child = PluginSpec::new("merged")
        .block_leaf::<Item>("run")
        .parse(|_| None)
        .render_text(|_, _| {})
        .finish();
    let plugin = PluginSpec::new("merged")
        .transform("run", |_, _| {})
        .with(child);
    MarkdownIt::builder().plugin(plugin).build();
}

#[test]
fn same_local_pair_names_preserve_shared_scanner_lengths() {
    #[derive(Debug)]
    struct Single;
    #[derive(Debug)]
    struct Double;
    let single = PluginSpec::new("single")
        .inline_pair::<Single>("run")
        .delimiter::<'|', 1, true>()
        .value(|| Single)
        .html_tag("i")
        .finish();
    let double = PluginSpec::new("double")
        .inline_pair::<Double>("run")
        .delimiter::<'|', 2, true>()
        .value(|| Double)
        .html_tag("b")
        .finish();
    let md = MarkdownIt::builder()
        .plugin(PluginSpec::new("group").with(single).with(double))
        .build();
    assert_eq!(md.render("|one| ||two||"), "<p><i>one</i> <b>two</b></p>\n");
}

#[test]
fn leaf_spec_can_be_registered_directly() {
    let md = MarkdownIt::builder().plugin(Plain::plugin()).build();
    assert_eq!(md.render("say @plain!"), "<p>say <i>plain</i>!</p>\n");
}

#[test]
fn leaf_specs_can_be_registered_together() {
    #[derive(Debug)]
    struct Bang;

    let bang = configured_leaf::<Bang, _, _>(
        "bang",
        '!',
        |cx| cx.consume("!").then_some(Bang),
        |_, html| {
            html.element("b").text("bang");
        },
    );

    let md = MarkdownIt::builder()
        .plugin(Word::plugin())
        .plugin(bang)
        .build();
    assert_eq!(
        md.render("@hello!"),
        "<p><span class=\"word\">hello</span><b>bang</b></p>\n"
    );
}

#[test]
fn plugin_spec_groups_leaf_specs() {
    #[derive(Debug)]
    struct Bang;

    let bang = configured_leaf::<Bang, _, _>(
        "bang",
        '!',
        |cx| cx.consume("!").then_some(Bang),
        |_, html| {
            html.element("b").text("bang");
        },
    );

    let group = PluginSpec::new("group").with(Plain::plugin()).with(bang);
    let md = MarkdownIt::builder().plugin(group).build();
    assert_eq!(md.render("@plain!"), "<p><i>plain</i><b>bang</b></p>\n");
}

#[test]
fn failed_parse_rolls_back_consumption() {
    let leaf = configured_leaf::<Word, _, _>(
        "rollback",
        '@',
        |cx| {
            if !cx.consume("@") {
                return None;
            }
            if cx.consume("ok") {
                Some(Word("ok".into()))
            } else {
                None
            }
        },
        |word, html| {
            html.element("b").text(&word.0);
        },
    );

    let md = MarkdownIt::builder().plugin(leaf).build();
    assert_eq!(md.render("@nope @ok"), "<p>@nope <b>ok</b></p>\n");
}

#[test]
fn html_text_and_attributes_are_escaped() {
    let leaf = configured_leaf::<Word, _, _>(
        "escape",
        '@',
        |cx| {
            cx.consume("@");
            Some(Word("<&\"".into()))
        },
        |word, html| {
            html.element("span").attr("title", &word.0).text(&word.0);
        },
    );

    let md = MarkdownIt::builder().plugin(leaf).build();
    assert_eq!(
        md.render("@"),
        "<p><span title=\"&lt;&amp;&quot;\">&lt;&amp;&quot;</span></p>\n"
    );
}

#[test]
#[should_panic(expected = "was added more than once")]
fn duplicate_plugins_panic() {
    MarkdownIt::builder()
        .plugin(PluginSpec::new("same"))
        .plugin(PluginSpec::new("same"))
        .build();
}

#[test]
fn nested_plugin_specs_keep_their_dependencies() {
    let later = configured_leaf::<Word, _, _>(
        "later",
        '@',
        |cx| cx.consume("@").then_some(Word("LATER".into())),
        |word, html| {
            html.text(&word.0);
        },
    );
    let first = configured_leaf::<Word, _, _>(
        "first",
        '@',
        |cx| cx.consume("@").then_some(Word("FIRST".into())),
        |word, html| {
            html.text(&word.0);
        },
    );

    let group = PluginSpec::new("group")
        .with(PluginSpec::new("later").with(later).after("first"))
        .with(PluginSpec::new("first").with(first));

    let md = MarkdownIt::builder().plugin(group).build();
    assert_eq!(md.render("@"), "<p>FIRST</p>\n");
}

#[test]
fn void_html_elements_respect_xhtml_out() {
    let br = configured_leaf::<Word, _, _>(
        "void",
        '^',
        |cx| cx.consume("^").then_some(Word("x".into())),
        |_, html| {
            html.element("br").void();
        },
    );

    let mut md = MarkdownIt::builder().plugin(br).build();
    assert_eq!(md.render("^"), "<p><br></p>\n");

    md.render_options.xhtml_out = true;
    assert_eq!(md.render("^"), "<p><br /></p>\n");
}

#[test]
fn nested_html_elements_are_ordered() {
    let leaf = configured_leaf::<Word, _, _>(
        "nested",
        '@',
        |cx| {
            cx.consume("@");
            Some(Word("x".into()))
        },
        |_, html| {
            html.element("div")
                .class("outer")
                .text("a")
                .element("span")
                .class("inner")
                .text("b");
        },
    );

    let md = MarkdownIt::builder().plugin(leaf).build();
    assert_eq!(
        md.render("@"),
        "<p><div class=\"outer\">a<span class=\"inner\">b</span></div></p>\n"
    );
}

#[test]
fn missing_before_and_after_targets_are_ignored_without_require() {
    let plugin = PluginSpec::new("optional")
        .before("missing-before")
        .after("missing-after");

    MarkdownIt::builder().plugin(plugin).build();
}

#[test]
#[should_panic(expected = "missing dependency")]
fn require_rejects_missing_targets() {
    let plugin = PluginSpec::new("required").require("missing");

    MarkdownIt::builder().plugin(plugin).build();
}

#[test]
fn inline_leaf_can_read_parser_configuration() {
    #[derive(Debug)]
    struct Leaf;

    let plugin = PluginSpec::new("config-leaf")
        .inline_leaf::<Leaf>("config-leaf")
        .marker('@')
        .parse(|cx| {
            assert_eq!(cx.markdown_it().max_nesting, 7);
            cx.consume("@").then_some(Leaf)
        })
        .render_html(|_, html| {
            html.text("leaf");
        })
        .finish();

    let md = MarkdownIt::builder()
        .plugin(PluginSpec::custom("configure", |md| md.max_nesting = 7))
        .plugin(plugin)
        .build();
    assert_eq!(md.render("a @"), "<p>a leaf</p>\n");
}
