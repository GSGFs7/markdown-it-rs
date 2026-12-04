//! Transitions (`----`, `====`, etc.).

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::section::{HeadingScanner, parse_adornment};

/// A `.rst` document transition (`<hr>`).
#[derive(Debug, Clone, Copy)]
pub struct Transition {
    pub marker: char,
}

struct TransitionHtmlRenderer;

impl NodeRenderer<Transition> for TransitionHtmlRenderer {
    fn render(
        &self,
        _: &Node,
        _: &Transition,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        if context.options().xhtml_out {
            output.write_str("<hr />");
        } else {
            output.write_str("<hr>");
        }
        context.cr(output);
    }
}

struct TransitionTextRenderer;

impl NodeRenderer<Transition> for TransitionTextRenderer {
    fn render(
        &self,
        _: &Node,
        _: &Transition,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
    }
}

/// Block rule matching standalone horizontal transitions (`>= 4` repeated punctuation chars).
pub struct TransitionScanner;

impl BlockRule for TransitionScanner {
    const NAMES: &'static [&'static str] = &["rst_transition"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        if state.line_indent(state.line()) != 0 {
            return None;
        }
        let (_, len) = parse_adornment(state.get_line(state.line()))?;
        (len >= 4).then_some(())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        if state.line_indent(state.line()) != 0 {
            return None;
        }
        let (marker, len) = parse_adornment(state.get_line(state.line()))?;
        if len < 4 {
            return None;
        }
        let node = state.document.create_node(Transition { marker });
        Some((Some(node), 1))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<TransitionScanner>()
        .after::<HeadingScanner>();
    md.add_renderer::<Transition, _>("html", TransitionHtmlRenderer);
    md.add_renderer::<Transition, _>("text", TransitionTextRenderer);
}
