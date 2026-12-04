//! Small rendering helpers built purely on `markdown_it::render` public APIs.

use markdown_it::document::{HtmlAttribute, Node, NodeValue};
use markdown_it::render::{NodeRenderer, RenderContext, Writer, escape_html};

pub(crate) fn write_escaped(output: &mut Writer, text: &str) {
    output.write_str(&escape_html(text));
}

pub(crate) fn write_open_tag(
    output: &mut Writer,
    tag: &str,
    attrs: &[HtmlAttribute],
    extra: &[(&str, &str)],
) {
    output.write_char('<');
    output.write_str(tag);

    let all_classes: Vec<&str> = extra
        .iter()
        .filter(|(k, v)| *k == "class" && !v.is_empty())
        .map(|(_, v)| *v)
        .chain(
            attrs
                .iter()
                .filter(|(k, v)| k == "class" && !v.is_empty())
                .map(|(_, v)| v.as_str()),
        )
        .collect();
    let mut emitted_class = false;

    for (k, v) in extra
        .iter()
        .copied()
        .chain(attrs.iter().map(|(k, v)| (k.as_str(), v.as_str())))
    {
        if k == "class" {
            if !emitted_class && !all_classes.is_empty() {
                emitted_class = true;
                output.write_str(" class=\"");
                for (idx, cls) in all_classes.iter().enumerate() {
                    if idx > 0 {
                        output.write_char(' ');
                    }
                    write_escaped(output, cls);
                }
                output.write_char('"');
            }
        } else {
            output.write_char(' ');
            write_escaped(output, k);
            output.write_str("=\"");
            write_escaped(output, v);
            output.write_char('"');
        }
    }
    output.write_char('>');
}

pub(crate) fn write_close_tag(output: &mut Writer, tag: &str) {
    output.write_str("</");
    output.write_str(tag);
    output.write_char('>');
}

pub(crate) struct BlockTagRenderer(pub(crate) &'static str);

impl<T: NodeValue> NodeRenderer<T> for BlockTagRenderer {
    fn render(&self, node: &Node, _: &T, context: &mut RenderContext<'_>, output: &mut Writer) {
        context.cr(output);
        write_open_tag(output, self.0, node.attrs(), &[]);
        context.render_children(node.id(), output);
        write_close_tag(output, self.0);
        context.cr(output);
    }
}

pub(crate) struct InlineTagRenderer(pub(crate) &'static str);

impl<T: NodeValue> NodeRenderer<T> for InlineTagRenderer {
    fn render(&self, node: &Node, _: &T, context: &mut RenderContext<'_>, output: &mut Writer) {
        write_open_tag(output, self.0, node.attrs(), &[]);
        context.render_children(node.id(), output);
        write_close_tag(output, self.0);
    }
}

pub(crate) struct PlainTextBlockRenderer;

impl<T: NodeValue> NodeRenderer<T> for PlainTextBlockRenderer {
    fn render(&self, node: &Node, _: &T, context: &mut RenderContext<'_>, output: &mut Writer) {
        context.cr(output);
        context.render_children(node.id(), output);
        context.cr(output);
    }
}

pub(crate) struct PlainTextInlineRenderer;

impl<T: NodeValue> NodeRenderer<T> for PlainTextInlineRenderer {
    fn render(&self, node: &Node, _: &T, context: &mut RenderContext<'_>, output: &mut Writer) {
        context.render_children(node.id(), output);
    }
}
