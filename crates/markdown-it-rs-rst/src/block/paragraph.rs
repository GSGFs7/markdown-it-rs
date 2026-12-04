//! `.rst` paragraphs with `::` literal-block trigger handling.

use markdown_it::MarkdownIt;
use markdown_it::document::NodeId;
use markdown_it::parser::block::{BlockRule, BlockState};

use crate::options::PendingLiteral;
use crate::render_util::{BlockTagRenderer, PlainTextBlockRenderer};

/// A `.rst` paragraph (`<p>`).
#[derive(Debug, Clone)]
pub struct Paragraph;

/// Fallback block rule for `.rst` paragraphs.
pub struct ParagraphScanner;

impl BlockRule for ParagraphScanner {
    const NAMES: &'static [&'static str] = &["rst_paragraph"];

    fn check(_: &mut BlockState<'_>) -> Option<()> {
        None
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        let mut next = start + 1;
        while next < state.line_max() {
            if state.is_empty(next) || state.line_indent(next) != 0 {
                break;
            }
            if state.test_rules_at(next) {
                break;
            }
            next += 1;
        }

        let (mut content, mapping) = state.get_lines(start, next, state.block_indent(), false);

        // Look ahead past blank lines to see if an indented or quoted literal block
        // follows a `::` ending.
        let mut after_blanks = next;
        while after_blanks < state.line_max() && state.is_empty(after_blanks) {
            after_blanks += 1;
        }
        let has_following_literal = after_blanks < state.line_max()
            && (state.line_indent(after_blanks) > 0
                || (state.line_indent(after_blanks) == 0
                    && state
                        .get_line(after_blanks)
                        .chars()
                        .next()
                        .is_some_and(|ch| ch.is_ascii_punctuation())));

        if has_following_literal {
            let trimmed = content.trim_end();
            if trimmed == "::" {
                let parent = state.parent_node();
                state
                    .root_ext_mut()
                    .get_or_insert_default::<PendingLiteral>()
                    .target = Some((parent, after_blanks));
                return Some((None, next - start));
            }
            if let Some(before) = trimmed.strip_suffix("::")
                && !before.ends_with('\\')
            {
                let parent = state.parent_node();
                state
                    .root_ext_mut()
                    .get_or_insert_default::<PendingLiteral>()
                    .target = Some((parent, after_blanks));

                if before.ends_with(char::is_whitespace) {
                    content = before.trim_end().to_owned();
                } else {
                    let mut rewritten = before.to_owned();
                    rewritten.push(':');
                    content = rewritten;
                }
            }
        }

        let paragraph = state.document.create_node(Paragraph);
        let pending = state.pending_inline(content, mapping);
        state.document.push_child(paragraph, pending);
        Some((Some(paragraph), next - start))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block.add_rule::<ParagraphScanner>().after_all();
    md.add_renderer::<Paragraph, _>("html", BlockTagRenderer("p"));
    md.add_renderer::<Paragraph, _>("text", PlainTextBlockRenderer);
}
