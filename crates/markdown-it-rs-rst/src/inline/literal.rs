//! `.rst` inline literals (```` ``code`` ````).

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::inline::{InlineRule, InlineState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::{is_valid_end_after, is_valid_start_before};
use crate::render_util::{write_close_tag, write_escaped, write_open_tag};

/// An `.rst` inline literal (```` ``code`` ````).
#[derive(Debug, Clone)]
pub struct InlineLiteral {
    pub content: String,
}

struct InlineLiteralHtmlRenderer;

impl NodeRenderer<InlineLiteral> for InlineLiteralHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        lit: &InlineLiteral,
        _: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        write_open_tag(output, "code", node.attrs(), &[]);
        write_escaped(output, &lit.content);
        write_close_tag(output, "code");
    }
}

struct InlineLiteralTextRenderer;

impl NodeRenderer<InlineLiteral> for InlineLiteralTextRenderer {
    fn render(
        &self,
        _: &Node,
        lit: &InlineLiteral,
        _: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        output.write_str(&lit.content);
    }
}

/// Inline rule for ```` ``inline literal`` ````.
pub struct InlineLiteralScanner;

fn scan_inline_literal(rem: &str) -> Option<(&str, usize)> {
    let rest = rem.strip_prefix("``")?;
    let first = rest.chars().next()?;
    if first.is_whitespace() {
        return None;
    }

    // Inline literals do not process backslash escapes; scan for the first closing ` `` `
    // preceded by non-whitespace and followed by a valid end-string boundary.
    let mut offset = 0;
    while let Some(rel) = rest[offset..].find("``") {
        let end = offset + rel;
        let body = &rest[..end];
        let after_end = end + 2;
        if !body.is_empty()
            && !body.chars().next_back().is_some_and(char::is_whitespace)
            && is_valid_end_after(rest[after_end..].chars().next())
        {
            return Some((body, 2 + after_end));
        }
        offset = end + 1;
    }
    None
}

impl InlineRule for InlineLiteralScanner {
    const MARKER: char = '`';
    const NAMES: &'static [&'static str] = &["rst_literal"];

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        scan_inline_literal(state.remaining()).map(|(_, len)| len)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        let (body, len) = scan_inline_literal(state.remaining())?;
        let content = body.to_owned();
        let node = state.document.create_node(InlineLiteral { content });
        Some((Some(node), len))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.inline.add_rule::<InlineLiteralScanner>();
    md.add_renderer::<InlineLiteral, _>("html", InlineLiteralHtmlRenderer);
    md.add_renderer::<InlineLiteral, _>("text", InlineLiteralTextRenderer);
}
