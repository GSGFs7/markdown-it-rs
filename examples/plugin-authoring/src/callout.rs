//! Low-level indented block container plugin.
//!
//! Matches a `>>> title` header followed by a body indented by 4 columns, using
//! only the encapsulated [`BlockState`] L2 APIs.
//!
//! # What it demonstrates
//!
//! - Writing a custom [`BlockRule`] container without accessing internal fields.
//! - Parsing a 4-space-indented body with
//!   [`BlockState::tokenize_nested_range_with_indent`] so ordinary body text is
//!   not treated as an indented code block.
//! - Inspecting [`NestedBlockStop`] to distinguish complete body parsing from
//!   early outdent or nesting-limit termination.

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState, NestedBlockStop};
use markdown_it::render::{NodeRenderer, RenderContext, Writer, escape_html};

const BODY_INDENT: usize = 4;

#[derive(Debug)]
pub struct Callout {
    pub title: String,
}

struct CalloutRule;

/// Install the low-level indented callout block rule and renderers.
pub fn install(md: &mut MarkdownIt) {
    md.block.add_rule::<CalloutRule>().before_all();
    md.add_renderer::<Callout, _>("html", CalloutHtmlRenderer);
    md.add_renderer::<Callout, _>("text", CalloutTextRenderer);
}

impl BlockRule for CalloutRule {
    const MARKERS: &'static [char] = &['>'];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        let line = state.line();
        if state.line_indent(line) >= state.markdown_it().max_indent {
            return None;
        }
        state.get_line(line).starts_with(">>> ").then_some(())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        if state.line_indent(start) >= state.markdown_it().max_indent {
            return None;
        }
        let title = state
            .get_line(start)
            .strip_prefix(">>> ")?
            .trim()
            .to_owned();

        let body_start = start + 1;
        let mut body_end = body_start;
        while body_end < state.line_max() {
            if state.is_empty(body_end) || state.line_indent(body_end) >= BODY_INDENT as i32 {
                body_end += 1;
            } else {
                break;
            }
        }
        while body_end > body_start && state.is_empty(body_end - 1) {
            body_end -= 1;
        }

        let node = state.document.create_node(Callout { title });
        let body_indent = state.block_indent().saturating_add(BODY_INDENT);
        let consumed_end = match state.tokenize_nested_range_with_indent(
            node,
            body_start..body_end,
            body_indent,
        )? {
            NestedBlockStop::Completed | NestedBlockStop::NestingLimit => body_end,
            NestedBlockStop::Outdented(line) => line,
        };
        Some((Some(node), consumed_end - start))
    }
}

struct CalloutHtmlRenderer;
impl NodeRenderer<Callout> for CalloutHtmlRenderer {
    fn render(&self, node: &Node, callout: &Callout, cx: &mut RenderContext<'_>, out: &mut Writer) {
        cx.cr(out);
        out.write_str("<div class=\"callout\" data-title=\"");
        out.write_str(&escape_html(&callout.title));
        out.write_str("\">");
        cx.render_children(node.id(), out);
        out.write_str("</div>");
        cx.cr(out);
    }
}

struct CalloutTextRenderer;
impl NodeRenderer<Callout> for CalloutTextRenderer {
    fn render(&self, node: &Node, callout: &Callout, cx: &mut RenderContext<'_>, out: &mut Writer) {
        cx.cr(out);
        out.write_str(&callout.title);
        out.write_str(":\n");
        cx.render_children(node.id(), out);
        cx.cr(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parser() -> MarkdownIt {
        let mut md = MarkdownIt::new();
        install(&mut md);
        md
    }

    #[test]
    fn indented_body_parses_as_blocks_instead_of_indented_code() {
        let md = parser();
        let src = ">>> Tip\n    Use **methods**.\n\n    - first\n    - second\n\noutside\n";
        assert_eq!(
            md.render(src),
            concat!(
                "<div class=\"callout\" data-title=\"Tip\">\n",
                "<p>Use <strong>methods</strong>.</p>\n",
                "<ul>\n<li>first</li>\n<li>second</li>\n</ul>\n",
                "</div>\n",
                "<p>outside</p>\n",
            )
        );
    }

    #[test]
    fn interrupts_paragraph_without_blank_line_and_stops_at_outdent() {
        let md = parser();
        let src = "before\n>>> Note\n    inside\nafter\n";
        assert_eq!(
            md.render(src),
            concat!(
                "<p>before</p>\n",
                "<div class=\"callout\" data-title=\"Note\">\n",
                "<p>inside</p>\n",
                "</div>\n",
                "<p>after</p>\n",
            )
        );
    }
}
