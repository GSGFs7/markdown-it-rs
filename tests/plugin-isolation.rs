//! Verify how the bundled plugins behave when registered independently and
//! when combined with other plugins.

use markdown_it::MarkdownIt;
use markdown_it::document::NodeId;
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::plugins::{cmark, extra, html};

#[test]
fn cmark_without_html_escapes_raw_html_and_preserves_block_shell_semantics() {
    let mut md = MarkdownIt::empty();
    cmark::add(&mut md);

    // Without `html`, raw HTML blocks and inlines remain escaped text.
    assert_eq!(
        md.render("- <div>raw</div>\n"),
        "<ul>\n<li>&lt;div&gt;raw&lt;/div&gt;</li>\n</ul>\n",
    );
    assert_eq!(
        md.render("![a <b>bold</b> c](/img)\n"),
        "<p><img src=\"/img\" alt=\"a &lt;b&gt;bold&lt;/b&gt; c\"></p>\n",
    );

    // Cmark's own shell-replacing blocks still insert the opening `<li>` break.
    assert_eq!(
        md.render("- ```js\n  code\n  ```\n"),
        "<ul>\n<li>\n<pre><code class=\"language-js\">code\n</code></pre>\n</li>\n</ul>\n",
    );
    assert_eq!(
        md.render("-     indented\n"),
        "<ul>\n<li>\n<pre><code>indented\n</code></pre>\n</li>\n</ul>\n",
    );

    // Adding `html` later activates HtmlBlock / HtmlInline semantics.
    html::add(&mut md);
    assert_eq!(
        md.render("- <div>raw</div>\n"),
        "<ul>\n<li>\n<div>raw</div>\n</li>\n</ul>\n",
    );
    let doc = md.parse("![a <b>bold</b> c](/img)\n");
    let has_html_inline = doc
        .events(doc.root())
        .any(|event| event.node().is::<html::html_inline::HtmlInline>());
    assert!(
        has_html_inline,
        "expected HtmlInline nodes inside image alt"
    );
    assert_eq!(
        md.render_document(&doc, "html"),
        "<p><img src=\"/img\" alt=\"a &lt;b&gt;bold&lt;/b&gt; c\"></p>\n",
    );
}

#[test]
fn tables_work_standalone_without_cmark() {
    let mut md = MarkdownIt::empty();
    extra::tables::add(&mut md);

    let input = "| Name | Value |\n| :--- | ---: |\n| a | 1 |\n| b | 2 |\n";
    let expected_html = concat!(
        "<table>\n",
        "<thead>\n",
        "<tr>\n",
        "<th style=\"text-align:left\">Name</th>\n",
        "<th style=\"text-align:right\">Value</th>\n",
        "</tr>\n",
        "</thead>\n",
        "<tbody>\n",
        "<tr>\n",
        "<td style=\"text-align:left\">a</td>\n",
        "<td style=\"text-align:right\">1</td>\n",
        "</tr>\n",
        "<tr>\n",
        "<td style=\"text-align:left\">b</td>\n",
        "<td style=\"text-align:right\">2</td>\n",
        "</tr>\n",
        "</tbody>\n",
        "</table>\n",
    );
    assert_eq!(md.render(input), expected_html);

    let doc = md.parse(input);
    assert_eq!(
        md.render_document(&doc, "text"),
        "Name\tValue\na\t1\nb\t2\n",
    );
}

#[test]
fn tables_keep_precedence_and_lazy_blockquotes_in_either_registration_order() {
    let mut tables_first = MarkdownIt::empty();
    extra::tables::add(&mut tables_first);
    cmark::add(&mut tables_first);

    let mut cmark_first = MarkdownIt::empty();
    cmark::add(&mut cmark_first);
    extra::tables::add(&mut cmark_first);

    for md in [&tables_first, &cmark_first] {
        // The table takes precedence over a multiline reference definition.
        let reference = md.render("[r]: /u \"a | b\n--- | ---\nx | y\"\n\n[r]\n");
        assert!(reference.starts_with("<table>\n"), "{reference}");
        assert!(
            reference.contains("<th>[r]: /u &quot;a</th>"),
            "{reference}"
        );
        assert!(reference.ends_with("</table>\n<p>[r]</p>\n"), "{reference}");

        // The fence-like marker stays literal in the table header.
        let fence = md.render("``` | b\n--- | ---\n1 | 2\n");
        assert!(fence.starts_with("<table>\n"), "{fence}");
        assert!(fence.contains("<th>```</th>"), "{fence}");

        assert_eq!(
            md.render("> quoted\na | b\n--- | ---\n1 | 2\n"),
            "<blockquote>\n<p>quoted\na | b\n--- | ---\n1 | 2</p>\n</blockquote>\n",
        );
    }
}

#[test]
fn custom_rule_with_fence_alias_can_run_before_tables() {
    struct CustomFence;

    impl BlockRule for CustomFence {
        const NAMES: &'static [&'static str] = &["fence"];

        fn run(_: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
            None
        }
    }

    let mut md = MarkdownIt::empty();
    cmark::add(&mut md);
    extra::tables::add(&mut md);
    md.block
        .add_rule::<CustomFence>()
        .before::<extra::tables::TableScanner>();

    assert_eq!(md.render("text"), "<p>text</p>\n");
}

#[test]
fn smartquotes_works_without_html_or_tables_and_gains_semantics_when_added() {
    let mut md = MarkdownIt::empty();
    cmark::add(&mut md);
    extra::smartquotes::add(&mut md);

    // Block boundaries from cmark isolate quotes.
    assert_eq!(
        md.render("\"one\n\ntwo\"\n"),
        "<p>&quot;one</p>\n<p>two&quot;</p>\n",
    );
    assert_eq!(
        md.render("- \"one\n- two\"\n"),
        "<ul>\n<li>&quot;one</li>\n<li>two&quot;</li>\n</ul>\n",
    );

    // Without `html`, `<a title="x">` is plain text so quotes are transformed.
    assert_eq!(
        md.render("<a title=\"x\">\"hi\"</a>\n"),
        "<p>&lt;a title=“x”&gt;“hi”&lt;/a&gt;</p>\n",
    );

    // Adding `html` protects attributes inside raw inline HTML.
    html::add(&mut md);
    assert_eq!(
        md.render("<a title=\"x\">\"hi\"</a>\n"),
        "<p><a title=\"x\">“hi”</a></p>\n",
    );

    // Adding `tables` isolates quotes across table cells without smartquotes importing tables.
    extra::tables::add(&mut md);
    assert_eq!(
        md.render("| \"one | two\" |\n| --- | --- |\n"),
        "<table>\n<thead>\n<tr>\n<th>&quot;one</th>\n<th>two&quot;</th>\n</tr>\n</thead>\n</table>\n",
    );
}

#[cfg(feature = "linkify")]
#[test]
fn linkify_works_without_html_and_respects_html_anchors_when_html_is_added() {
    let mut md = MarkdownIt::empty();
    cmark::add(&mut md);
    extra::linkify::add(&mut md);

    // Without `html`, `<a href="...">` is literal text so bare URLs are linkified.
    assert_eq!(
        md.render("<a href=\"/x\">https://example.com</a>\n"),
        "<p>&lt;a href=&quot;/x&quot;&gt;<a href=\"https://example.com\">https://example.com</a>&lt;/a&gt;</p>\n",
    );

    // Once `html` is registered, raw `<a>...</a>` suppresses nested linkification.
    html::add(&mut md);
    assert_eq!(
        md.render("<a href=\"/x\">https://example.com</a>\n"),
        "<p><a href=\"/x\">https://example.com</a></p>\n",
    );
}
