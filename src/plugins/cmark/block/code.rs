//! Indented code block
//!
//! Parses anything indented with 4 spaces.
//!
//! <https://spec.commonmark.org/0.30/#indented-code-block>
use crate::MarkdownIt;
use crate::document::{Node, NodeId};
use crate::parser::block::{BlockRule, BlockState};
use crate::render::{NodeRenderer, RenderContext, write_html_close, write_html_open};

const CODE_INDENT: i32 = 4;

pub fn add(md: &mut MarkdownIt) {
    md.block.add_rule::<CodeScanner>();
    md.add_renderer::<CodeBlock, _>("html", CodeBlockRenderer);
    md.add_renderer::<CodeBlock, _>("text", CodeBlockTextRenderer);
    md.max_indent = CODE_INDENT;
}

#[derive(Debug)]
pub struct CodeBlock {
    content: String,
}

impl CodeBlock {
    /// Create an indented code block payload.
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
        }
    }

    /// Borrow the decoded code text.
    pub fn as_str(&self) -> &str {
        &self.content
    }

    /// Replace the decoded code text.
    pub fn set_content(&mut self, content: impl Into<String>) {
        self.content = content.into();
    }
}

struct CodeBlockRenderer;

impl NodeRenderer<CodeBlock> for CodeBlockRenderer {
    fn render(
        &self,
        node: &Node,
        code: &CodeBlock,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        render_code_block_html(node, code, context, output, |content, output| {
            output.write_escaped_html(content);
        });
    }
}

struct CodeBlockTextRenderer;

impl NodeRenderer<CodeBlock> for CodeBlockTextRenderer {
    fn render(
        &self,
        _: &Node,
        code: &CodeBlock,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        context.cr(output);
        output.write_str(&code.content);
        context.cr(output);
    }
}

#[doc(hidden)]
pub struct CodeScanner;

impl BlockRule for CodeScanner {
    const NAMES: &'static [&'static str] = &["code"];
    const CAN_INTERRUPT: bool = false;

    fn check(_: &mut BlockState<'_>) -> Option<()> {
        None
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        if state.line_indent(state.line) < CODE_INDENT {
            return None;
        }

        let mut next_line = state.line + 1;
        let mut last = next_line;

        while next_line < state.line_max {
            if state.is_empty(next_line) {
                next_line += 1;
                continue;
            }

            if state.line_indent(next_line) >= CODE_INDENT {
                next_line += 1;
                last = next_line;
                continue;
            }

            break;
        }

        let (content, _mapping) = state.get_lines(
            state.line,
            last,
            CODE_INDENT as usize + state.blk_indent,
            true,
        );

        let node = state.document.create_node(CodeBlock::new(content));

        Some((Some(node), last - state.line))
    }
}

pub(crate) fn render_code_block_html(
    node: &Node,
    code: &CodeBlock,
    context: &mut RenderContext<'_>,
    output: &mut crate::render::Writer,
    write_body: impl FnOnce(&str, &mut crate::render::Writer),
) {
    context.cr(output);
    write_html_open(output, "pre", &[]);
    write_html_open(output, "code", node.attrs());
    write_body(&code.content, output);
    write_html_close(output, "code");
    write_html_close(output, "pre");
    context.cr(output);
}
