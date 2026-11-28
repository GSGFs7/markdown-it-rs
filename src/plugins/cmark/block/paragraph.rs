//! Paragraph
//!
//! This is the default rule if nothing else matches.
//!
//! <https://spec.commonmark.org/0.30/#paragraph>
use crate::MarkdownIt;
use crate::document::NodeId;
use crate::parser::block::{BlockRule, BlockState};
use crate::render::{HtmlBlockElementRenderer, PlainTextBlockRenderer};

pub fn add(md: &mut MarkdownIt) {
    md.block.add_rule::<ParagraphScanner>().after_all();
    md.renderers
        .add::<Paragraph, _>("html", HtmlBlockElementRenderer("p"));
    md.add_renderer::<Paragraph, _>("text", PlainTextBlockRenderer);
}

impl BlockRule for ParagraphScanner {
    const NAMES: &'static [&'static str] = &["paragraph"];

    fn check(_: &mut BlockState<'_>) -> Option<()> {
        None // can't interrupt anything
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start_line = state.line;
        let mut next_line = start_line;

        // jump line-by-line until an empty one or EOF
        loop {
            next_line += 1;
            if next_line >= state.line_max || state.is_empty(next_line) {
                break;
            }

            // this may be a code block normally, but after paragraph
            // it's considered a lazy continuation regardless of what's there
            if state.line_indent(next_line) >= state.md.max_indent {
                continue;
            }

            // quirk for blockquotes, this line should already be checked by that rule
            if state.line_offsets[next_line].indent_nonspace < 0 {
                continue;
            }

            // Some tags can terminate paragraph without empty line.
            let interrupted = test_paragraph_rules_at(state, next_line);
            if interrupted {
                break;
            }
        }

        let (content, mapping) = state.get_lines(start_line, next_line, state.blk_indent, false);
        let paragraph = state.document.create_node(Paragraph);
        let pending = state.pending_inline(content, mapping);
        state.document.push_child(paragraph, pending);
        Some((Some(paragraph), next_line - start_line))
    }
}

#[derive(Debug)]
pub struct Paragraph;

#[doc(hidden)]
pub struct ParagraphScanner;

/// Temporary plugin context: list interruption restrictions apply only to paragraphs.
#[derive(Debug)]
pub(super) struct ParagraphInterrupt;

fn test_paragraph_rules_at(state: &mut BlockState<'_>, line: usize) -> bool {
    struct InterruptGuard<'s, 'a> {
        state: &'s mut BlockState<'a>,
        old_line: usize,
        old_context: Option<ParagraphInterrupt>,
    }
    impl Drop for InterruptGuard<'_, '_> {
        fn drop(&mut self) {
            self.state.line = self.old_line;
            if let Some(old_context) = self.old_context.take() {
                self.state.root_ext.insert(old_context);
            } else {
                self.state.root_ext.remove::<ParagraphInterrupt>();
            }
        }
    }

    let old_line = state.line;
    let old_context = state.root_ext.insert(ParagraphInterrupt);
    let guard = InterruptGuard {
        state,
        old_line,
        old_context,
    };
    guard.state.line = line;
    guard.state.test_rules_at_line()
}

pub(super) fn test_paragraph_rules_at_line(state: &mut BlockState<'_>) -> bool {
    let line = state.line;
    test_paragraph_rules_at(state, line)
}
