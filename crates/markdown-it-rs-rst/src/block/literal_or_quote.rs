//! Indented blocks: literal blocks (after `::`), quoted literal blocks,
//! Python doctest blocks (`>>>`), and indented blockquotes (with optional attribution).

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::definition_list::DefinitionListScanner;
use crate::options::PendingLiteral;
use crate::render_util::{PlainTextBlockRenderer, write_close_tag, write_escaped, write_open_tag};

/// A `.rst` literal code block (triggered by a preceding `::`).
#[derive(Debug, Clone)]
pub struct LiteralBlock {
    pub content: String,
}

/// A `.rst` Python doctest block (`>>> ...`).
#[derive(Debug, Clone)]
pub struct DoctestBlock {
    pub content: String,
}

/// A `.rst` indented block quote.
#[derive(Debug, Clone)]
pub struct Blockquote;

/// Attribution line at the end of a [`Blockquote`] (`-- Author`).
#[derive(Debug, Clone)]
pub struct BlockquoteAttribution;

struct LiteralBlockHtmlRenderer;

impl NodeRenderer<LiteralBlock> for LiteralBlockHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        block: &LiteralBlock,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "pre", node.attrs(), &[]);
        output.write_str("<code>");
        write_escaped(output, &block.content);
        output.write_str("</code></pre>");
        context.cr(output);
    }
}

struct LiteralBlockTextRenderer;

impl NodeRenderer<LiteralBlock> for LiteralBlockTextRenderer {
    fn render(
        &self,
        _: &Node,
        block: &LiteralBlock,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        output.write_str(&block.content);
        context.cr(output);
    }
}

struct DoctestBlockHtmlRenderer;

impl NodeRenderer<DoctestBlock> for DoctestBlockHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        block: &DoctestBlock,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "pre", node.attrs(), &[("class", "doctest-block")]);
        write_escaped(output, &block.content);
        output.write_str("</pre>");
        context.cr(output);
    }
}

struct DoctestBlockTextRenderer;

impl NodeRenderer<DoctestBlock> for DoctestBlockTextRenderer {
    fn render(
        &self,
        _: &Node,
        block: &DoctestBlock,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        output.write_str(&block.content);
        context.cr(output);
    }
}

struct BlockquoteHtmlRenderer;

impl NodeRenderer<Blockquote> for BlockquoteHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        _: &Blockquote,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "blockquote", node.attrs(), &[]);
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, "blockquote");
        context.cr(output);
    }
}

struct BlockquoteAttributionHtmlRenderer;

impl NodeRenderer<BlockquoteAttribution> for BlockquoteAttributionHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        _: &BlockquoteAttribution,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "p", node.attrs(), &[("class", "attribution")]);
        output.write_str("\u{2014}");
        context.render_children(node.id(), output);
        write_close_tag(output, "p");
        context.cr(output);
    }
}

struct BlockquoteAttributionTextRenderer;

impl NodeRenderer<BlockquoteAttribution> for BlockquoteAttributionTextRenderer {
    fn render(
        &self,
        node: &Node,
        _: &BlockquoteAttribution,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        output.write_str("\u{2014}");
        context.render_children(node.id(), output);
        context.cr(output);
    }
}

fn take_pending_literal(state: &mut BlockState<'_>, start: usize) -> bool {
    let parent = state.parent_node();
    state
        .root_ext_mut()
        .get_mut::<PendingLiteral>()
        .and_then(|pending| {
            if pending.target == Some((parent, start)) {
                pending.target = None;
                Some(())
            } else {
                None
            }
        })
        .is_some()
}

pub(crate) fn strip_attribution_prefix(line: &str) -> Option<&str> {
    let rest = if let Some(after) = line.strip_prefix('\u{2014}') {
        after
    } else if let Some(after) = line.strip_prefix("---") {
        if after.starts_with('-') {
            return None;
        }
        after
    } else {
        let after = line.strip_prefix("--")?;
        if after.starts_with('-') {
            return None;
        }
        after
    };
    let trimmed = rest.trim_start();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Block rule handling quoted literal blocks (`::` followed by unindented lines
/// sharing a leading ASCII punctuation character such as `>`).
pub struct QuotedLiteralScanner;

impl BlockRule for QuotedLiteralScanner {
    const NAMES: &'static [&'static str] = &["rst_quoted_literal"];

    fn check(_: &mut BlockState<'_>) -> Option<()> {
        None
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        if state.line_indent(start) != 0 {
            return None;
        }
        let parent = state.parent_node();
        let is_pending = state
            .root_ext()
            .get::<PendingLiteral>()
            .is_some_and(|pending| pending.target == Some((parent, start)));
        if !is_pending {
            return None;
        }

        let quote_char = state.get_line(start).chars().next()?;
        if !quote_char.is_ascii_punctuation() {
            return None;
        }
        take_pending_literal(state, start);

        let mut end = start + 1;
        while end < state.line_max() {
            if state.is_empty(end) || state.line_indent(end) != 0 {
                break;
            }
            if !state.get_line(end).starts_with(quote_char) {
                break;
            }
            end += 1;
        }

        let (content, _) = state.get_lines(start, end, state.block_indent(), true);
        let node = state.document.create_node(LiteralBlock { content });
        Some((Some(node), end - start))
    }
}

/// Block rule handling interactive Python doctest blocks (`>>> ...`).
pub struct DoctestScanner;

impl BlockRule for DoctestScanner {
    const MARKERS: &'static [char] = &['>'];
    const NAMES: &'static [&'static str] = &["rst_doctest"];

    fn check(_: &mut BlockState<'_>) -> Option<()> {
        None
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        if state.line_indent(start) != 0 {
            return None;
        }
        let first = state.get_line(start).trim_end();
        if first != ">>>" && !first.starts_with(">>> ") {
            return None;
        }

        let mut end = start + 1;
        while end < state.line_max() && !state.is_empty(end) {
            end += 1;
        }

        let (content, _) = state.get_lines(start, end, state.block_indent(), true);
        let node = state.document.create_node(DoctestBlock { content });
        Some((Some(node), end - start))
    }
}

/// Block rule handling indented blocks (`LiteralBlock` or `Blockquote`).
pub struct IndentedBlockScanner;

impl BlockRule for IndentedBlockScanner {
    const NAMES: &'static [&'static str] = &["rst_indented"];

    fn check(_: &mut BlockState<'_>) -> Option<()> {
        None
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        if state.line_indent(start) <= 0 {
            return None;
        }

        let mut line = start;
        let mut end = start;
        while line < state.line_max() {
            if state.is_empty(line) {
                line += 1;
                continue;
            }
            if state.line_indent(line) <= 0 {
                break;
            }
            line += 1;
            end = line;
        }

        let min_indent = (start..end)
            .filter(|&l| !state.is_empty(l))
            .map(|l| state.line_indent(l).max(0) as usize)
            .min()
            .unwrap_or(0);
        let body_indent = state.block_indent().saturating_add(min_indent);

        if take_pending_literal(state, start) {
            let (content, _) = state.get_lines(start, end, body_indent, true);
            let node = state.document.create_node(LiteralBlock { content });
            return Some((Some(node), end - start));
        }

        // Check if the last blank-line-separated paragraph inside the blockquote
        // is an attribution (`-- Author`, `--- Author`, or `— Author`).
        let mut last_para_start = end;
        while last_para_start > start && !state.is_empty(last_para_start - 1) {
            last_para_start -= 1;
        }
        let attribution_split = if last_para_start > start
            && state.line_indent(last_para_start).max(0) as usize == min_indent
            && let Some(first_rest) =
                strip_attribution_prefix(state.get_line(last_para_start).trim_end())
        {
            let mut attr_text = first_rest.to_owned();
            for l in last_para_start + 1..end {
                attr_text.push('\n');
                attr_text.push_str(state.get_line(l).trim());
            }
            let mut body_end = last_para_start;
            while body_end > start && state.is_empty(body_end - 1) {
                body_end -= 1;
            }
            (body_end > start).then_some((body_end, attr_text))
        } else {
            None
        };

        let node = state.document.create_node(Blockquote);
        if let Some((body_end, attr_text)) = attribution_split {
            let _ = state.tokenize_nested_range_with_indent(node, start..body_end, body_indent);
            let attr_node = state.document.create_node(BlockquoteAttribution);
            let pending = state.pending_inline(attr_text, Default::default());
            state.document.push_child(attr_node, pending);
            state.document.push_child(node, attr_node);
        } else {
            let _ = state.tokenize_nested_range_with_indent(node, start..end, body_indent);
        }
        Some((Some(node), end - start))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block.add_rule::<QuotedLiteralScanner>().before_all();
    md.block
        .add_rule::<DoctestScanner>()
        .after::<DefinitionListScanner>();
    md.block
        .add_rule::<IndentedBlockScanner>()
        .after::<DoctestScanner>();
    md.add_renderer::<LiteralBlock, _>("html", LiteralBlockHtmlRenderer);
    md.add_renderer::<LiteralBlock, _>("text", LiteralBlockTextRenderer);
    md.add_renderer::<DoctestBlock, _>("html", DoctestBlockHtmlRenderer);
    md.add_renderer::<DoctestBlock, _>("text", DoctestBlockTextRenderer);
    md.add_renderer::<Blockquote, _>("html", BlockquoteHtmlRenderer);
    md.add_renderer::<Blockquote, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<BlockquoteAttribution, _>("html", BlockquoteAttributionHtmlRenderer);
    md.add_renderer::<BlockquoteAttribution, _>("text", BlockquoteAttributionTextRenderer);
}
