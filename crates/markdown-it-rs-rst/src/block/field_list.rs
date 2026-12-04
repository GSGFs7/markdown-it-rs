//! `.rst` field lists (`:param x: description\n  continuation`).

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::list::ListScanner;
use crate::render_util::{
    BlockTagRenderer,
    PlainTextBlockRenderer,
    write_close_tag,
    write_escaped,
    write_open_tag,
};

/// A `.rst` field list container (`<dl class="field-list">`).
#[derive(Debug, Clone)]
pub struct FieldList;

/// A field name (`<dt>`).
#[derive(Debug, Clone)]
pub struct FieldName {
    pub name: String,
}

/// A field body (`<dd>`).
#[derive(Debug, Clone)]
pub struct FieldBody;

struct FieldListHtmlRenderer;

impl NodeRenderer<FieldList> for FieldListHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        _: &FieldList,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "dl", node.attrs(), &[("class", "field-list")]);
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, "dl");
        context.cr(output);
    }
}

struct FieldNameHtmlRenderer;

impl NodeRenderer<FieldName> for FieldNameHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        field: &FieldName,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "dt", node.attrs(), &[]);
        write_escaped(output, &field.name);
        write_close_tag(output, "dt");
        context.cr(output);
    }
}

struct FieldNameTextRenderer;

impl NodeRenderer<FieldName> for FieldNameTextRenderer {
    fn render(
        &self,
        _: &Node,
        field: &FieldName,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        output.write_str(&field.name);
        output.write_str(": ");
    }
}

struct FieldHeader {
    name: String,
    /// Bytes to strip from `get_line(line)` to reach the field body content.
    prefix_bytes: usize,
}

/// Parse `:field name: [body]` from a line.
fn parse_field_header(line: &str) -> Option<FieldHeader> {
    let rest = line.strip_prefix(':')?;
    if rest.is_empty() || rest.starts_with([' ', '\t', ':']) {
        return None;
    }

    // Find closing unescaped `:` followed by whitespace or EOL (not `` ` ``, which is a role).
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next_len = rest[i + 1..].chars().next().map_or(1, char::len_utf8);
            i += 1 + next_len;
            continue;
        }
        if bytes[i] == b':' {
            let after = &rest[i + 1..];
            if after.is_empty() || after.starts_with([' ', '\t']) {
                let raw_name = &rest[..i];
                if raw_name.is_empty() || raw_name.ends_with(char::is_whitespace) {
                    return None;
                }
                let ws_bytes = after
                    .bytes()
                    .take_while(|b| matches!(b, b' ' | b'\t'))
                    .count();
                return Some(FieldHeader {
                    name: crate::inline::unescape_rst(raw_name),
                    prefix_bytes: 1 + i + 1 + ws_bytes,
                });
            }
            // `:role:\`text\`` is an inline role, not a field list.
            if after.starts_with('`') {
                return None;
            }
        }
        let step = rest[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
    }
    None
}

/// Block rule for `.rst` field lists.
pub struct FieldListScanner;

impl BlockRule for FieldListScanner {
    const MARKERS: &'static [char] = &[':'];
    const NAMES: &'static [&'static str] = &["rst_field_list"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        if state.line_indent(state.line()) != 0 {
            return None;
        }
        parse_field_header(state.get_line(state.line())).map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        if state.line_indent(start) != 0 {
            return None;
        }
        let first = parse_field_header(state.get_line(start))?;

        let list_node = state.document.create_node(FieldList);
        let mut cursor = start;
        let mut last_end = start;
        let mut current = Some(first);

        while let Some(header) = current.take() {
            let field_start = cursor;
            let mut scan = field_start + 1;
            let mut field_end = field_start + 1;
            while scan < state.line_max() {
                if state.is_empty(scan) {
                    scan += 1;
                    continue;
                }
                if state.line_indent(scan) <= 0 {
                    break;
                }
                scan += 1;
                field_end = scan;
            }

            let min_cont_indent = (field_start + 1..field_end)
                .filter(|&line| !state.is_empty(line))
                .map(|line| state.line_indent(line).max(0) as usize)
                .min()
                .unwrap_or(1);
            let body_indent = state.block_indent().saturating_add(min_cont_indent);

            let dt = state.document.create_node(FieldName { name: header.name });
            let dd = state.document.create_node(FieldBody);
            let _ = state.tokenize_nested_range_with_prefix(
                dd,
                field_start..field_end,
                body_indent,
                |line, _| (line == field_start).then_some(header.prefix_bytes),
            );
            state.document.push_child(list_node, dt);
            state.document.push_child(list_node, dd);

            last_end = field_end;

            let mut next = field_end;
            while next < state.line_max() && state.is_empty(next) {
                next += 1;
            }
            if next < state.line_max()
                && state.line_indent(next) == 0
                && let Some(next_header) = parse_field_header(state.get_line(next))
            {
                cursor = next;
                current = Some(next_header);
            }
        }

        Some((Some(list_node), last_end - start))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<FieldListScanner>()
        .after::<ListScanner>();
    md.add_renderer::<FieldList, _>("html", FieldListHtmlRenderer);
    md.add_renderer::<FieldList, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<FieldName, _>("html", FieldNameHtmlRenderer);
    md.add_renderer::<FieldName, _>("text", FieldNameTextRenderer);
    md.add_renderer::<FieldBody, _>("html", BlockTagRenderer("dd"));
    md.add_renderer::<FieldBody, _>("text", PlainTextBlockRenderer);
}
