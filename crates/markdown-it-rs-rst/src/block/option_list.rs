//! `.rst` option lists (`-a, --all  description\n  continuation`).

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::field_list::FieldListScanner;
use crate::render_util::{PlainTextBlockRenderer, write_close_tag, write_escaped, write_open_tag};

/// A `.rst` option list (`<table class="option-list">`).
#[derive(Debug, Clone)]
pub struct OptionList;

/// A single option row (`<tr>`) containing option strings (`<td class="option-group">`)
/// and parsed description blocks (`<td>`).
#[derive(Debug, Clone)]
pub struct OptionItem {
    pub options: Vec<String>,
}

struct OptionListHtmlRenderer;

impl NodeRenderer<OptionList> for OptionListHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        _: &OptionList,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "table", node.attrs(), &[("class", "option-list")]);
        context.cr(output);
        output.write_str("<tbody>");
        context.cr(output);
        context.render_children(node.id(), output);
        output.write_str("</tbody>");
        context.cr(output);
        write_close_tag(output, "table");
        context.cr(output);
    }
}

struct OptionItemHtmlRenderer;

impl NodeRenderer<OptionItem> for OptionItemHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        item: &OptionItem,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "tr", node.attrs(), &[]);
        context.cr(output);
        output.write_str("<td class=\"option-group\">");
        for (idx, opt) in item.options.iter().enumerate() {
            if idx > 0 {
                output.write_str(", ");
            }
            output.write_str("<kbd>");
            write_escaped(output, opt);
            output.write_str("</kbd>");
        }
        output.write_str("</td>");
        context.cr(output);
        output.write_str("<td>");
        context.cr(output);
        context.render_children(node.id(), output);
        output.write_str("</td>");
        context.cr(output);
        write_close_tag(output, "tr");
        context.cr(output);
    }
}

struct OptionItemTextRenderer;

impl NodeRenderer<OptionItem> for OptionItemTextRenderer {
    fn render(
        &self,
        node: &Node,
        item: &OptionItem,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        output.write_str(&item.options.join(", "));
        output.write_str("  ");
        context.render_children(node.id(), output);
    }
}

struct ParsedOptionLine {
    options: Vec<String>,
    /// Byte offset inside `get_line(line)` where description begins, or `None`
    /// if the description starts on the following indented line.
    desc_offset: Option<usize>,
}

fn is_single_option_token(s: &str) -> bool {
    let trimmed = s.trim();
    if let Some(long) = trimmed.strip_prefix("--") {
        let mut parts = long.splitn(2, [' ', '=']);
        let name = parts.next().unwrap_or("");
        return !name.is_empty()
            && name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    }
    if let Some(short) = trimmed.strip_prefix('-') {
        let mut chars = short.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !first.is_ascii_alphanumeric() {
            return false;
        }
        let rest = chars.as_str();
        return rest.is_empty()
            || rest.starts_with(' ')
            || rest.starts_with('=')
            || rest.starts_with('<');
    }
    false
}

fn parse_option_group(group: &str) -> Option<Vec<String>> {
    let parts: Vec<String> = group.split(", ").map(|s| s.trim().to_owned()).collect();
    if parts.is_empty() || !parts.iter().all(|p| is_single_option_token(p)) {
        return None;
    }
    Some(parts)
}

fn parse_option_line(state: &BlockState<'_>, line: usize) -> Option<ParsedOptionLine> {
    if line >= state.line_max() || state.is_empty(line) || state.line_indent(line) != 0 {
        return None;
    }
    let text = state.get_line(line).trim_end();
    if !text.starts_with('-') {
        return None;
    }

    // Look for `>= 2` consecutive spaces separating the option group from inline description.
    if let Some(sep) = text.find("  ") {
        let group = &text[..sep];
        let options = parse_option_group(group)?;
        let ws = text[sep..].bytes().take_while(|&b| b == b' ').count();
        return Some(ParsedOptionLine {
            options,
            desc_offset: Some(sep + ws),
        });
    }

    // Otherwise description must start on the immediately following indented line.
    if line + 1 < state.line_max() && !state.is_empty(line + 1) && state.line_indent(line + 1) > 0 {
        let options = parse_option_group(text)?;
        return Some(ParsedOptionLine {
            options,
            desc_offset: None,
        });
    }

    None
}

/// Block rule recognizing `.rst` option lists.
pub struct OptionListScanner;

impl BlockRule for OptionListScanner {
    const MARKERS: &'static [char] = &['-'];
    const NAMES: &'static [&'static str] = &["rst_option_list"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        parse_option_line(state, state.line()).map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        let first = parse_option_line(state, start)?;

        let list_node = state.document.create_node(OptionList);
        let mut cursor = start;
        let mut last_end = start;
        let mut current = Some(first);

        while let Some(parsed) = current.take() {
            let item_start = cursor;
            let mut scan = item_start + 1;
            let mut item_end = item_start + 1;
            while scan < state.line_max() {
                if state.is_empty(scan) {
                    scan += 1;
                    continue;
                }
                if state.line_indent(scan) <= 0 {
                    break;
                }
                scan += 1;
                item_end = scan;
            }

            let min_cont_indent = (item_start + 1..item_end)
                .filter(|&line| !state.is_empty(line))
                .map(|line| state.line_indent(line).max(0) as usize)
                .min()
                .unwrap_or(2);
            let body_indent = state.block_indent().saturating_add(min_cont_indent);

            let item_node = state.document.create_node(OptionItem {
                options: parsed.options,
            });
            if let Some(desc_offset) = parsed.desc_offset {
                let _ = state.tokenize_nested_range_with_prefix(
                    item_node,
                    item_start..item_end,
                    body_indent,
                    |line, _| (line == item_start).then_some(desc_offset),
                );
            } else if item_start + 1 < item_end {
                let _ = state.tokenize_nested_range_with_indent(
                    item_node,
                    item_start + 1..item_end,
                    body_indent,
                );
            }
            state.document.push_child(list_node, item_node);

            last_end = item_end;

            let mut next = item_end;
            while next < state.line_max() && state.is_empty(next) {
                next += 1;
            }
            if next < state.line_max()
                && let Some(next_opt) = parse_option_line(state, next)
            {
                cursor = next;
                current = Some(next_opt);
            }
        }

        Some((Some(list_node), last_end - start))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<OptionListScanner>()
        .after::<FieldListScanner>();
    md.add_renderer::<OptionList, _>("html", OptionListHtmlRenderer);
    md.add_renderer::<OptionList, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<OptionItem, _>("html", OptionItemHtmlRenderer);
    md.add_renderer::<OptionItem, _>("text", OptionItemTextRenderer);
}
