//! Ordered and bullet lists
//!
//! This plugin parses both kinds of lists (bullet and ordered) as well as list items.
//!
//! looks like `1. this` or `- this`
//!
//!  - <https://spec.commonmark.org/0.30/#lists>
//!  - <https://spec.commonmark.org/0.30/#list-items>
use crate::MarkdownIt;
use crate::document::{Document, Node, NodeId};
use crate::parser::block::{BlockInterrupt, BlockRule, BlockState, find_indent_of_from_column};
use crate::plugins::cmark::block::hr::HrScanner;
use crate::plugins::cmark::block::paragraph::Paragraph;
use crate::render::{
    NodeRenderer,
    PlainTextBlockRenderer,
    RenderContext,
    write_html_attrs_with,
    write_html_close,
    write_html_open,
};

#[derive(Debug)]
pub struct OrderedList {
    pub start: u32,
    pub marker: char,
}

struct OrderedListRenderer;

impl NodeRenderer<OrderedList> for OrderedListRenderer {
    fn render(
        &self,
        node: &Node,
        list: &OrderedList,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        if list.start == 1 {
            render_list_container(node, context, output, "ol", node.attrs());
            return;
        }

        let mut buf = [0u8; 10];
        let start_str = format_u32_stack(list.start, &mut buf);
        context.cr(output);
        let attrs = node.attrs();
        if attrs.is_empty() {
            output.write_str("<ol start=\"");
            output.write_str(start_str);
            output.write_str("\">");
        } else {
            output.write_str("<ol");
            write_html_attrs_with(output, attrs, &[("start", start_str)]);
            output.write_char('>');
        }
        context.cr(output);
        context.render_children(node.id(), output);
        context.cr(output);
        write_html_close(output, "ol");
        context.cr(output);
    }
}

fn format_u32_stack(mut value: u32, buf: &mut [u8; 10]) -> &str {
    let mut pos = buf.len();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[pos..]).expect("ASCII decimal digits are valid UTF-8")
}

#[derive(Debug)]
pub struct BulletList {
    pub marker: char,
}

struct BulletListRenderer;

impl NodeRenderer<BulletList> for BulletListRenderer {
    fn render(
        &self,
        node: &Node,
        _: &BulletList,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        render_list_container(node, context, output, "ul", node.attrs());
    }
}

#[derive(Debug)]
pub struct ListItem;

/// Marks a block that needs a separator after a flattened tight-list paragraph.
#[derive(Debug)]
struct AfterTightParagraph;

/// Whether this block replaces markdown-it's default block shell (`<tag>`,
/// children, `</tag>`), which is what `renderToken` produces.
///
/// markdown-it renders these blocks through custom rules, which do not emit
/// the default separator after a hidden tight-list paragraph.
fn replaces_block_shell(node: &Node) -> bool {
    node.is::<super::fence::CodeFence>()
        || node.is::<super::code::CodeBlock>()
        || node.is::<crate::plugins::html::html_block::HtmlBlock>()
}

struct ListItemRenderer;

impl NodeRenderer<ListItem> for ListItemRenderer {
    fn render(
        &self,
        node: &Node,
        _: &ListItem,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        write_html_open(output, "li", node.attrs());
        // markdown-it's default `renderToken` opens `<li>` on its own line when
        // the first block is not inline or hidden.
        let first_visible = node.children().iter().find(|&&child| {
            !context
                .document()
                .node(child)
                .is::<super::reference::Definition>()
        });
        if first_visible.is_some_and(|&child| replaces_block_shell(context.document().node(child)))
        {
            context.cr(output);
        }
        for &child in node.children() {
            let child_node = context.document().node(child);
            // Deliberately not `cr`: the preceding text may already end in a
            // newline (a trailing `&#10;`), and markdown-it still adds one.
            if child_node.ext().get::<AfterTightParagraph>().is_some() {
                output.write_char('\n');
            }
            context.render_node(child, output);
        }
        write_html_close(output, "li");
        context.cr(output);
    }
}

fn render_list_container(
    node: &Node,
    context: &mut RenderContext<'_>,
    output: &mut crate::render::Writer,
    tag: &str,
    attrs: &[crate::document::HtmlAttribute],
) {
    context.cr(output);
    write_html_open(output, tag, attrs);
    context.cr(output);
    context.render_children(node.id(), output);
    context.cr(output);
    write_html_close(output, tag);
    context.cr(output);
}

pub fn add(md: &mut MarkdownIt) {
    md.block.add_rule::<ListScanner>().after::<HrScanner>();
    md.add_renderer::<OrderedList, _>("html", OrderedListRenderer);
    md.add_renderer::<BulletList, _>("html", BulletListRenderer);
    md.add_renderer::<ListItem, _>("html", ListItemRenderer);
    md.add_renderer::<OrderedList, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<BulletList, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<ListItem, _>("text", PlainTextBlockRenderer);
}

#[doc(hidden)]
pub struct ListScanner;

impl ListScanner {
    // Search `[-+*][\n ]`, returns next pos after marker on success
    // or -1 on fail.
    fn skip_bullet_list_marker(src: &str) -> Option<usize> {
        let mut chars = src.chars();

        let Some('*' | '-' | '+') = chars.next() else {
            return None;
        };

        match chars.next() {
            Some(' ' | '\t') | None => Some(1),
            Some(_) => None, // " -test " - is not a list item
        }
    }

    // Search `\d+[.)][\n ]`, returns next pos after marker on success
    // or -1 on fail.
    fn skip_ordered_list_marker(src: &str) -> Option<usize> {
        let mut chars = src.chars();
        let Some('0'..='9') = chars.next() else {
            return None;
        };

        let mut pos = 1;
        loop {
            pos += 1;
            match chars.next() {
                Some('0'..='9') => {
                    // List marker should have no more than 9 digits
                    // (prevents integer overflow in browsers)
                    if pos >= 10 {
                        return None;
                    }
                }
                Some(')' | '.') => {
                    // found valid marker
                    break;
                }
                Some(_) | None => {
                    return None;
                }
            }
        }

        match chars.next() {
            Some(' ' | '\t') | None => Some(pos),
            Some(_) => None, // " 1.test " - is not a list item
        }
    }

    fn mark_tight_paragraphs(document: &mut Document, item: NodeId) {
        document.rewrite_children(item, |document, nodes| {
            let mut index = 0;
            let mut after_paragraph = false;
            while index < nodes.len() {
                let node = nodes[index];
                let block = document.node(node);
                if block.is::<Paragraph>() {
                    let children = document.take_children(node);
                    let count = children.len();
                    nodes.splice(index..index + 1, children);
                    document.discard_node(node);
                    after_paragraph = true;
                    index += count;
                } else {
                    if !block.is::<super::reference::Definition>() {
                        // Use the original block type before a transform can
                        // replace its payload (for example, syntax highlighting).
                        if after_paragraph && !replaces_block_shell(block) {
                            document
                                .node_mut(node)
                                .ext_mut()
                                .insert(AfterTightParagraph);
                        }
                        after_paragraph = false;
                    }
                    index += 1;
                }
            }
        });
    }
}

fn scan_list_marker(
    current_line: &str,
    line_indent: i32,
    list_indent: Option<u32>,
    indent_nonspace: i32,
    blk_indent: usize,
    max_indent: i32,
    paragraph_interrupt: bool,
) -> Option<(usize, Option<u32>, char)> {
    if line_indent >= max_indent {
        return None;
    }

    // Special case:
    //  - item 1
    //   - item 2
    //    - item 3
    //     - item 4
    //      - this one is a paragraph continuation
    if let Some(list_indent) = list_indent {
        if indent_nonspace - list_indent as i32 >= max_indent && indent_nonspace < blk_indent as i32
        {
            return None;
        }
    }

    let mut is_terminating_paragraph = false;

    // limit conditions when list can interrupt
    // a paragraph (validation mode only)
    if paragraph_interrupt {
        // Next list item should still terminate previous list item;
        //
        // This code can fail if plugins use blkIndent as well as lists,
        // but I hope the spec gets fixed long before that happens.
        //
        if line_indent >= 0 {
            is_terminating_paragraph = true;
        }
    }

    let marker_value;
    let pos_after_marker;

    // Detect list type and position after marker
    if let Some(p) = ListScanner::skip_ordered_list_marker(current_line) {
        pos_after_marker = p;
        let int = str::parse(&current_line[..pos_after_marker - 1]).unwrap();
        marker_value = Some(int);

        // If we're starting a new ordered list right after
        // a paragraph, it should start with 1.
        if is_terminating_paragraph && int != 1 {
            return None;
        }
    } else {
        let p = ListScanner::skip_bullet_list_marker(current_line)?;
        pos_after_marker = p;
        marker_value = None;
    }

    // If we're starting a new unordered list right after
    // a paragraph, first line should not be empty.
    if is_terminating_paragraph {
        let mut chars = current_line[pos_after_marker..].chars();
        loop {
            match chars.next() {
                Some(' ' | '\t') => {}
                Some(_) => break,
                None => return None,
            }
        }
    }

    // We should terminate list on style change. Remember first one to compare.
    let marker_char = current_line[..pos_after_marker]
        .chars()
        .next_back()
        .unwrap();

    Some((pos_after_marker, marker_value, marker_char))
}

fn find_marker(state: &mut BlockState<'_>, silent: bool) -> Option<(usize, Option<u32>, char)> {
    let line = state.line;
    scan_list_marker(
        state.get_line(line),
        state.line_indent(line),
        state.list_indent,
        state.line_offsets[line].indent_nonspace,
        state.blk_indent,
        state.md.max_indent,
        silent && state.interrupt() == BlockInterrupt::Paragraph,
    )
}

impl BlockRule for ListScanner {
    const MARKERS: &'static [char] = &[
        '*', '+', '-', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9',
    ];
    const NAMES: &'static [&'static str] = &["list"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        if state.document.node(state.node).is::<BulletList>()
            || state.document.node(state.node).is::<OrderedList>()
        {
            return None;
        }

        find_marker(state, true).map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let (mut pos_after_marker, marker_value, marker_char) = find_marker(state, false)?;

        let new_node = if let Some(int) = marker_value {
            state.document.create_node(OrderedList {
                start: int,
                marker: marker_char,
            })
        } else {
            state.document.create_node(BulletList {
                marker: marker_char,
            })
        };

        let start_line = state.line;
        struct ListGuard<'s, 'a> {
            state: &'s mut BlockState<'a>,
            old_node: NodeId,
            start_line: usize,
        }
        impl Drop for ListGuard<'_, '_> {
            fn drop(&mut self) {
                self.state.line = self.start_line;
                self.state.node = self.old_node;
            }
        }

        let old_node = std::mem::replace(&mut state.node, new_node);
        let list_guard = ListGuard {
            state,
            old_node,
            start_line,
        };
        let state = &mut *list_guard.state;

        //
        // Iterate list items
        //

        let mut next_line = start_line;
        let mut prev_empty_end = false;
        let mut tight = true;

        while next_line < state.line_max {
            let offsets = state.line_offsets[next_line];
            let line_start = offsets.line_start();
            let line_end = offsets.line_end();
            let initial = offsets.indent_nonspace as usize + pos_after_marker;

            let column = (initial as i32 + offsets.tab_offset()).max(0) as usize;
            let (mut indent_after_marker, first_nonspace) = find_indent_of_from_column(
                &state.src[line_start..line_end],
                pos_after_marker + offsets.first_nonspace() - line_start,
                column,
            );

            let reached_end_of_line = first_nonspace == line_end - line_start;
            let indent_nonspace = initial + indent_after_marker;

            #[allow(clippy::if_same_then_else)]
            if reached_end_of_line {
                // trimming space in "-    \n  3" case, indent is 1 here
                indent_after_marker = 1;
            } else if indent_after_marker as i32 > state.md.max_indent {
                // If we have more than the max indent, the indent is 1
                // (the rest is just indented code block)
                indent_after_marker = 1;
            }

            // "  -  test"
            //  ^^^^^ - calculating total length of this thing
            let indent = initial + indent_after_marker;

            // Run subparser & write tokens with unwind-safe restoration.
            struct ListItemGuard<'s, 'a> {
                state: &'s mut BlockState<'a>,
                item_line: usize,
                old_node: NodeId,
                old_tight: bool,
                old_list_indent: Option<u32>,
                old_blk_indent: usize,
                old_line_min: usize,
                old_level: u32,
                old_lineoffset: Option<crate::parser::block::LineOffset>,
            }
            impl Drop for ListItemGuard<'_, '_> {
                fn drop(&mut self) {
                    self.state.blk_indent = self.old_blk_indent;
                    self.state.list_indent = self.old_list_indent;
                    self.state.line_min = self.old_line_min;
                    self.state.level = self.old_level;
                    if let Some(offset) = self.old_lineoffset.take() {
                        self.state.line_offsets[self.item_line] = offset;
                    }
                    self.state.tight = self.old_tight;
                    self.state.node = self.old_node;
                }
            }

            let item_node = state.document.create_node(ListItem);
            let old_node = std::mem::replace(&mut state.node, item_node);
            let old_tight = state.tight;
            let old_lineoffset = offsets;
            let old_list_indent = state.list_indent;
            let old_blk_indent = state.blk_indent;
            let old_line_min = state.line_min;
            let old_level = state.level;

            let item_guard = ListItemGuard {
                state,
                item_line: next_line,
                old_node,
                old_tight,
                old_list_indent,
                old_blk_indent,
                old_line_min,
                old_level,
                old_lineoffset: Some(old_lineoffset),
            };
            let item_state = &mut *item_guard.state;

            //  - example list
            // ^ listIndent position will be here
            //   ^ blkIndent position will be here
            //
            item_state.list_indent = Some(old_blk_indent as u32);
            item_state.blk_indent = indent;
            item_state.line_min = next_line;

            item_state.tight = true;
            let line_start = item_state.line_offsets[next_line].line_start();
            item_state.line_offsets[next_line].set_first_nonspace(first_nonspace + line_start);
            item_state.line_offsets[next_line].indent_nonspace = indent_nonspace as i32;

            if reached_end_of_line && item_state.is_empty(next_line + 1) {
                // workaround for this case
                // (list item is empty, list terminates before "foo"):
                // ~~~~~~~~
                //   -
                //
                //     foo
                // ~~~~~~~~
                item_state.line = if item_state.line + 2 < item_state.line_max {
                    item_state.line + 2
                } else {
                    item_state.line_max
                }
            } else {
                item_state.line = next_line;
                // markdown-it counts both the list and its item as containers.
                item_state.level = old_level.saturating_add(1);
                item_state.tokenize_nested();
            }

            // If any of list item is tight, mark list as tight
            if !item_state.tight || prev_empty_end {
                tight = false;
            }

            // Item become loose if finish with empty line,
            // but we should filter last element, because it means list finish
            let end_line = item_state.line;
            prev_empty_end = (end_line - next_line) > 1 && item_state.is_empty(end_line - 1);
            drop(item_guard);

            #[cfg(feature = "sourcemap")]
            {
                let srcmap = state.get_map(next_line, end_line - 1);
                state.document.node_mut(item_node).set_srcmap(srcmap);
            }
            state.document.push_child(state.node, item_node);
            next_line = end_line;
            state.line = next_line;

            if next_line >= state.line_max {
                break;
            }

            //
            // Try to check if list is terminated or continued.
            //
            if state.line_indent(next_line) < 0 {
                break;
            }

            if state.line_indent(next_line) >= state.md.max_indent {
                break;
            }

            // fail if terminating block found
            if state.test_rules_at_line() {
                break;
            }

            let current_line = state.get_line(state.line);

            // fail if list has another type
            #[allow(clippy::collapsible_else_if)]
            if marker_value.is_some() {
                if let Some(p) = Self::skip_ordered_list_marker(current_line) {
                    pos_after_marker = p;
                } else {
                    break;
                }
            } else {
                if let Some(p) = Self::skip_bullet_list_marker(current_line) {
                    pos_after_marker = p;
                } else {
                    break;
                }
            }

            let next_marker_char = current_line[..pos_after_marker]
                .chars()
                .next_back()
                .unwrap();
            if next_marker_char != marker_char {
                break;
            }
        }

        // mark paragraphs tight if needed
        if tight {
            let items = state.document.children(state.node).to_vec();
            for child in items {
                debug_assert!(state.document.node(child).is::<ListItem>());
                Self::mark_tight_paragraphs(state.document, child);
            }
        }

        // Finalize list
        drop(list_guard);
        Some((Some(new_node), next_line - start_line))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tight_paragraph_separator_preserves_a_trailing_entity_newline() {
        let md = crate::MarkdownIt::with_preset(crate::presets::Preset::MarkdownItDefault);
        assert_eq!(
            md.render("- x&#10;\n  a | b\n  --- | ---"),
            concat!(
                "<ul>\n<li>x\n\n<table>\n<thead>\n<tr>\n",
                "<th>a</th>\n<th>b</th>\n</tr>\n</thead>\n</table>\n</li>\n</ul>\n",
            ),
        );
        assert_eq!(
            md.render("- x&#10;\n  - nested"),
            "<ul>\n<li>x\n\n<ul>\n<li>nested</li>\n</ul>\n</li>\n</ul>\n",
        );
        assert_eq!(md.render("- x&#10;"), "<ul>\n<li>x\n</li>\n</ul>\n");
    }

    #[test]
    fn tight_paragraph_separator_skips_self_laying_out_blocks() {
        let mut md = crate::MarkdownIt::with_preset(crate::presets::Preset::MarkdownItDefault);
        crate::plugins::html::add(&mut md);
        // Fences, indented code and raw HTML replace markdown-it's default block
        // shell, so they never receive the separator line.
        for (source, expected) in [
            (
                "- x&#10;\n  ```js\n  code\n  ```",
                concat!(
                    "<ul>\n<li>x\n<pre><code class=\"language-js\">code\n",
                    "</code></pre>\n</li>\n</ul>\n",
                ),
            ),
            (
                "- x&#10;\n      indented",
                "<ul>\n<li>x\n\nindented</li>\n</ul>\n",
            ),
            (
                "- x&#10;\n  <div>raw</div>",
                "<ul>\n<li>x\n<div>raw</div></li>\n</ul>\n",
            ),
        ] {
            assert_eq!(md.render(source), expected, "{source:?}");
        }

        // Starting an item with such a block still needs the `<li>` line break.
        for (source, expected) in [
            (
                "- ```js\n  code\n  ```",
                concat!(
                    "<ul>\n<li>\n<pre><code class=\"language-js\">code\n",
                    "</code></pre>\n</li>\n</ul>\n",
                ),
            ),
            (
                "- <div>raw</div>",
                "<ul>\n<li>\n<div>raw</div></li>\n</ul>\n",
            ),
        ] {
            assert_eq!(md.render(source), expected, "{source:?}");
        }
    }

    #[cfg(feature = "syntect")]
    #[test]
    fn highlighted_fence_preserves_tight_paragraph_spacing() {
        let mut md = crate::MarkdownIt::with_preset(crate::presets::Preset::MarkdownItDefault);
        crate::plugins::extra::syntect::add(&mut md);

        for (suffix, newline) in [("", ""), ("&#10;", "\n")] {
            let html = md.render(&format!("- x{suffix}\n  ```rust\n  let x = 1;\n  ```"));
            let prefix = format!(
                "<ul>\n<li>x{newline}<pre><code class=\"language-rust\"><span class=\"syntect-line\">",
            );
            assert!(html.starts_with(&prefix), "{html:?}");
        }
    }

    #[test]
    fn paragraph_and_setext_content_keep_list_interrupt_restrictions() {
        for preset in [
            crate::presets::Preset::MarkdownItDefault,
            crate::presets::Preset::CommonMark,
        ] {
            let md = crate::MarkdownIt::with_preset(preset);
            for marker in ["+", "*", "1.", "2. bar", "0) bar"] {
                assert_eq!(
                    md.render(&format!("foo\n{marker}")),
                    format!("<p>foo\n{marker}</p>\n")
                );
                assert_eq!(
                    md.render(&format!("foo\n{marker}\n===")),
                    format!("<h1>foo\n{marker}</h1>\n")
                );
            }
            assert_eq!(
                md.render("foo\n1. bar"),
                "<p>foo</p>\n<ol>\n<li>bar</li>\n</ol>\n"
            );
            assert_eq!(
                md.render("plain\n\n> foo\n-\n\nplain\n2. bar"),
                "<p>plain</p>\n<blockquote>\n<p>foo</p>\n</blockquote>\n<ul>\n<li></li>\n</ul>\n<p>plain\n2. bar</p>\n"
            );
        }
    }

    #[test]
    fn respects_max_nesting() {
        let mut md = crate::MarkdownIt::empty();
        crate::plugins::cmark::add(&mut md);
        md.max_nesting = 10;

        let html = md.render(&format!("{}x", "- ".repeat(100)));

        assert_eq!(html.matches("<ul>").count(), 5);
    }

    #[test]
    fn nested_list_content_respects_container_depth() {
        let mut md = crate::MarkdownIt::empty();
        crate::plugins::cmark::add(&mut md);
        let source = "- one\n  - two\n\n    continuation";

        for limit in [3, 4] {
            md.max_nesting = limit;
            assert_eq!(
                md.render(source),
                "<ul>\n<li>one\n<ul>\n<li></li>\n</ul>\n</li>\n</ul>\n"
            );
        }

        md.max_nesting = 5;
        assert_eq!(
            md.render(source),
            "<ul>\n<li>one\n<ul>\n<li>\n<p>two</p>\n<p>continuation</p>\n</li>\n</ul>\n</li>\n</ul>\n"
        );
    }

    #[test]
    fn list_depth_is_restored_for_siblings_and_following_blocks() {
        let mut md = crate::MarkdownIt::empty();
        crate::plugins::cmark::add(&mut md);
        md.max_nesting = 3;

        assert_eq!(
            md.render("1. one\n2. two\n\nafter\n\n> quote"),
            "<ol>\n<li>one</li>\n<li>two</li>\n</ol>\n<p>after</p>\n<blockquote>\n<p>quote</p>\n</blockquote>\n"
        );
    }

    #[test]
    fn ordered_list_renderer_formats_start_with_and_without_attrs() {
        let md = crate::MarkdownIt::new();
        for (start, expected_open) in [
            (0u32, "<ol start=\"0\">"),
            (1, "<ol>"),
            (42, "<ol start=\"42\">"),
            (u32::MAX, "<ol start=\"4294967295\">"),
        ] {
            let mut doc = md.parse("1. item\n");
            let list_id = doc.children(doc.root())[0];
            doc.value_mut::<super::OrderedList>(list_id).unwrap().start = start;
            assert_eq!(
                md.render_document(&doc, "html"),
                format!("{expected_open}\n<li>item</li>\n</ol>\n")
            );
        }

        let mut doc = md.parse("5. item\n");
        let list_id = doc.children(doc.root())[0];
        doc.node_mut(list_id)
            .attrs_mut()
            .extend([("class".into(), "steps".into()), ("id".into(), "s1".into())]);
        assert_eq!(
            md.render_document(&doc, "html"),
            "<ol class=\"steps\" id=\"s1\" start=\"5\">\n<li>item</li>\n</ol>\n"
        );
    }
}
