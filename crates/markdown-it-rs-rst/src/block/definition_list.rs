//! `.rst` definition lists (`Term : classifier\n    Definition body`).

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::simple_table::SimpleTableScanner;
use crate::render_util::{
    BlockTagRenderer,
    PlainTextBlockRenderer,
    write_close_tag,
    write_escaped,
    write_open_tag,
};

/// A `.rst` definition list (`<dl>`).
#[derive(Debug, Clone)]
pub struct DefinitionList;

/// A definition term (`<dt>`) with optional classifiers (` : classifier`).
#[derive(Debug, Clone)]
pub struct DefinitionTerm {
    pub classifiers: Vec<String>,
}

/// A definition body (`<dd>`).
#[derive(Debug, Clone)]
pub struct DefinitionBody;

struct DefinitionListHtmlRenderer;

impl NodeRenderer<DefinitionList> for DefinitionListHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        _: &DefinitionList,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "dl", node.attrs(), &[]);
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, "dl");
        context.cr(output);
    }
}

struct DefinitionTermHtmlRenderer;

impl NodeRenderer<DefinitionTerm> for DefinitionTermHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        term: &DefinitionTerm,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "dt", node.attrs(), &[]);
        context.render_children(node.id(), output);
        for classifier in &term.classifiers {
            output.write_str(" <span class=\"classifier\">");
            write_escaped(output, classifier);
            output.write_str("</span>");
        }
        write_close_tag(output, "dt");
        context.cr(output);
    }
}

struct DefinitionTermTextRenderer;

impl NodeRenderer<DefinitionTerm> for DefinitionTermTextRenderer {
    fn render(
        &self,
        node: &Node,
        term: &DefinitionTerm,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        context.render_children(node.id(), output);
        for classifier in &term.classifiers {
            output.write_str(" : ");
            output.write_str(classifier);
        }
        context.cr(output);
    }
}

/// Split `term : classifier 1 : classifier 2` into `(term_byte_len, classifiers)`.
fn split_term_and_classifiers(line: &str) -> (usize, Vec<String>) {
    let trimmed = line.trim_end();
    let Some(first_sep) = trimmed.find(" : ") else {
        return (trimmed.len(), Vec::new());
    };
    let classifiers = trimmed[first_sep + 3..]
        .split(" : ")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    (first_sep, classifiers)
}

fn is_definition_start_at(state: &BlockState<'_>, line: usize) -> bool {
    if line + 1 >= state.line_max() {
        return false;
    }
    if state.is_empty(line) || state.line_indent(line) != 0 {
        return false;
    }
    let term = state.get_line(line).trim_end();
    if term.is_empty()
        || term == ".."
        || term.starts_with(".. ")
        || term.starts_with("..\t")
        || term.ends_with("::")
    {
        return false;
    }
    !state.is_empty(line + 1) && state.line_indent(line + 1) > 0
}

/// Block rule recognizing `.rst` definition lists.
pub struct DefinitionListScanner;

impl BlockRule for DefinitionListScanner {
    const NAMES: &'static [&'static str] = &["rst_definition_list"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        is_definition_start_at(state, state.line()).then_some(())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        if !is_definition_start_at(state, start) {
            return None;
        }

        let list_node = state.document.create_node(DefinitionList);
        let mut cursor = start;
        let mut last_end = start;

        while is_definition_start_at(state, cursor) {
            let term_line = cursor;
            let (term_len, classifiers) = split_term_and_classifiers(state.get_line(term_line));
            let dt = state.document.create_node(DefinitionTerm { classifiers });
            if let Some(pending) = state.pending_inline_slice(term_line, 0..term_len) {
                state.document.push_child(dt, pending);
            }

            let body_start = term_line + 1;
            let mut scan = body_start;
            let mut body_end = body_start;
            while scan < state.line_max() {
                if state.is_empty(scan) {
                    scan += 1;
                    continue;
                }
                if state.line_indent(scan) <= 0 {
                    break;
                }
                scan += 1;
                body_end = scan;
            }

            let min_indent = (body_start..body_end)
                .filter(|&line| !state.is_empty(line))
                .map(|line| state.line_indent(line).max(0) as usize)
                .min()
                .unwrap_or(1);
            let body_indent = state.block_indent().saturating_add(min_indent);

            let dd = state.document.create_node(DefinitionBody);
            let _ = state.tokenize_nested_range_with_indent(dd, body_start..body_end, body_indent);
            state.document.push_child(list_node, dt);
            state.document.push_child(list_node, dd);

            last_end = body_end;

            let mut next = body_end;
            while next < state.line_max() && state.is_empty(next) {
                next += 1;
            }
            if next < state.line_max() && is_definition_start_at(state, next) {
                cursor = next;
            } else {
                break;
            }
        }

        Some((Some(list_node), last_end - start))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<DefinitionListScanner>()
        .after::<SimpleTableScanner>();
    md.add_renderer::<DefinitionList, _>("html", DefinitionListHtmlRenderer);
    md.add_renderer::<DefinitionList, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<DefinitionTerm, _>("html", DefinitionTermHtmlRenderer);
    md.add_renderer::<DefinitionTerm, _>("text", DefinitionTermTextRenderer);
    md.add_renderer::<DefinitionBody, _>("html", BlockTagRenderer("dd"));
    md.add_renderer::<DefinitionBody, _>("text", PlainTextBlockRenderer);
}
