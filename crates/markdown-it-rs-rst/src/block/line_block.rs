//! `.rst` line blocks (`| First line\n|   Indented line`).

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::option_list::OptionListScanner;
use crate::render_util::{PlainTextBlockRenderer, write_close_tag, write_open_tag};

/// A `.rst` line block container (`<div class="line-block">`).
#[derive(Debug, Clone)]
pub struct LineBlock;

/// A single line inside a [`LineBlock`] (`<div class="line">`).
#[derive(Debug, Clone)]
pub struct LineBlockLine {
    pub is_empty: bool,
}

struct LineBlockHtmlRenderer;

impl NodeRenderer<LineBlock> for LineBlockHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        _: &LineBlock,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "div", node.attrs(), &[("class", "line-block")]);
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, "div");
        context.cr(output);
    }
}

struct LineBlockLineHtmlRenderer;

impl NodeRenderer<LineBlockLine> for LineBlockLineHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        line: &LineBlockLine,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "div", node.attrs(), &[("class", "line")]);
        if line.is_empty {
            output.write_str("<br>");
        } else {
            context.render_children(node.id(), output);
        }
        write_close_tag(output, "div");
        context.cr(output);
    }
}

/// Parse a `| ...` line, returning `(extra_indent_spaces, content_after_indent)`.
fn parse_line_block_entry(line: &str) -> Option<(usize, &str)> {
    let trimmed_end = line.trim_end();
    if trimmed_end == "|" {
        return Some((0, ""));
    }
    let rest = trimmed_end.strip_prefix("| ")?;
    let extra_indent = rest.bytes().take_while(|&b| b == b' ').count();
    Some((extra_indent, &rest[extra_indent..]))
}

/// Block rule for `.rst` line blocks.
pub struct LineBlockScanner;

impl BlockRule for LineBlockScanner {
    const MARKERS: &'static [char] = &['|'];
    const NAMES: &'static [&'static str] = &["rst_line_block"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        if state.line_indent(state.line()) != 0 {
            return None;
        }
        parse_line_block_entry(state.get_line(state.line())).map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        if state.line_indent(start) != 0 {
            return None;
        }
        let first = parse_line_block_entry(state.get_line(start))?;
        let mut entries: Vec<(usize, String)> = vec![(first.0, first.1.to_owned())];
        let mut cursor = start + 1;

        while cursor < state.line_max() && !state.is_empty(cursor) {
            let indent = state.line_indent(cursor);
            if indent == 0
                && let Some((extra, text)) = parse_line_block_entry(state.get_line(cursor))
            {
                entries.push((extra, text.to_owned()));
                cursor += 1;
            } else if indent > 0 {
                // Continuation line for the previous `| ...` entry.
                let cont = state.get_line(cursor).trim();
                if let Some((_, prev)) = entries.last_mut() {
                    if !prev.is_empty() {
                        prev.push('\n');
                    }
                    prev.push_str(cont);
                }
                cursor += 1;
            } else {
                break;
            }
        }

        let base_indent = if entries[0].1.is_empty() {
            0
        } else {
            entries
                .iter()
                .filter(|(_, text)| !text.is_empty())
                .map(|(indent, _)| *indent)
                .min()
                .unwrap_or(0)
        };
        let root_block = state.document.create_node(LineBlock);
        let mut indent_stack: Vec<(usize, NodeId)> = vec![(base_indent, root_block)];

        for (indent, text) in entries {
            let is_empty = text.is_empty();
            if !is_empty {
                let mut current_indent = indent_stack.last().unwrap().0;
                while indent < current_indent && indent_stack.len() > 1 {
                    indent_stack.pop();
                    current_indent = indent_stack.last().unwrap().0;
                }
                if indent > current_indent {
                    let nested = state.document.create_node(LineBlock);
                    let parent = indent_stack.last().unwrap().1;
                    state.document.push_child(parent, nested);
                    indent_stack.push((indent, nested));
                }
            }

            let parent = indent_stack.last().unwrap().1;
            let line_node = state.document.create_node(LineBlockLine { is_empty });
            if !is_empty {
                let pending = state.pending_inline(text, Default::default());
                state.document.push_child(line_node, pending);
            }
            state.document.push_child(parent, line_node);
        }

        Some((Some(root_block), cursor - start))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<LineBlockScanner>()
        .after::<OptionListScanner>();
    md.add_renderer::<LineBlock, _>("html", LineBlockHtmlRenderer);
    md.add_renderer::<LineBlock, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<LineBlockLine, _>("html", LineBlockLineHtmlRenderer);
    md.add_renderer::<LineBlockLine, _>("text", PlainTextBlockRenderer);
}
