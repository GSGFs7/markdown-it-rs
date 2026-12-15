//! [GFM tables](https://github.github.com/gfm/#tables-extension-).
//!
//! ```rust
//! let mut md = markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(&mut md);
//! markdown_it::plugins::extra::tables::add(&mut md);
//!
//! let html = md.render("| A | B |\n| :--- | ---: |\n| 1 | 2 |");
//! assert!(html.contains(r#"<th style="text-align:left">A</th>"#));
//! assert!(html.contains(r#"<td style="text-align:right">2</td>"#));
//! ```
use std::ops::ControlFlow;

use crate::MarkdownIt;
use crate::common::utils::{is_js_blank, is_js_whitespace};
use crate::document::{Node, NodeId};
use crate::parser::block::{BlockInterrupt, BlockRule, BlockState};
use crate::plugins::cmark::block::blockquote::BlockquoteScanner;
use crate::plugins::cmark::block::fence::FenceScanner;
use crate::plugins::cmark::block::heading::HeadingScanner;
use crate::plugins::cmark::block::list::ListScanner;
use crate::plugins::cmark::block::reference::ReferenceScanner;
use crate::render::{
    NodeRenderer,
    PlainTextBlockRenderer,
    RenderContext,
    TransparentRenderer,
    write_html_close,
    write_html_open,
    write_html_open_with,
};

// Limit the number of empty cells synthesized for short table rows. Without
// this cap, a table with N header columns and N one-cell body rows produces
// O(N^2) AST nodes and output from O(N) input.
//
// Keep this aligned with markdown-it's limit. See:
// https://github.com/markdown-it/markdown-it/issues/1000
const MAX_AUTOCOMPLETED_CELLS: usize = 0x10000;

/// AST node for a GFM table (`<table>`).
#[derive(Debug)]
pub struct Table {
    /// Column alignments parsed from the delimiter row.
    pub alignments: Vec<ColumnAlignment>,
}

struct TableRenderer;

impl NodeRenderer<Table> for TableRenderer {
    fn render(
        &self,
        node: &Node,
        value: &Table,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        let old_context = context.ext().remove::<TableRenderContext>();
        context.ext().insert(TableRenderContext {
            head: false,
            alignments: value.alignments.clone(),
            index: 0,
        });

        render_block_container(node, context, output, "table");

        context.ext().remove::<TableRenderContext>();
        if let Some(old_context) = old_context {
            context.ext().insert(old_context);
        }
    }
}

/// Per-render table state stored in [`RenderContext::ext`].
#[derive(Debug, Default)]
pub struct TableRenderContext {
    /// Whether the renderer is currently inside [`TableHead`].
    pub head: bool,
    /// Zero-based column index of the next cell in the current row.
    pub index: usize,
    /// Column alignments copied from the enclosing [`Table`].
    pub alignments: Vec<ColumnAlignment>,
}

/// AST node for a table header section (`<thead>`).
#[derive(Debug)]
pub struct TableHead;

struct TableHeadRenderer;

impl NodeRenderer<TableHead> for TableHeadRenderer {
    fn render(
        &self,
        node: &Node,
        _: &TableHead,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        context
            .ext()
            .get_or_insert_default::<TableRenderContext>()
            .head = true;
        render_block_container(node, context, output, "thead");
        context
            .ext()
            .get_or_insert_default::<TableRenderContext>()
            .head = false;
    }
}

/// AST node for a table body section (`<tbody>`).
#[derive(Debug)]
pub struct TableBody;

struct TableBodyRenderer;

impl NodeRenderer<TableBody> for TableBodyRenderer {
    fn render(
        &self,
        node: &Node,
        _: &TableBody,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        render_block_container(node, context, output, "tbody");
    }
}

/// AST node for a table row (`<tr>`).
#[derive(Debug)]
pub struct TableRow;

struct TableRowRenderer;

impl NodeRenderer<TableRow> for TableRowRenderer {
    fn render(
        &self,
        node: &Node,
        _: &TableRow,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        context
            .ext()
            .get_or_insert_default::<TableRenderContext>()
            .index = 0;
        render_block_container(node, context, output, "tr");
    }
}

struct TableRowTextRenderer;

impl NodeRenderer<TableRow> for TableRowTextRenderer {
    fn render(
        &self,
        node: &Node,
        _: &TableRow,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        context.cr(output);
        for (index, &cell) in node.children().iter().enumerate() {
            if index != 0 {
                output.write_char('\t');
            }
            context.render_node(cell, output);
        }
        context.cr(output);
    }
}

/// AST node for a table cell (`<th>` inside [`TableHead`], `<td>` inside [`TableBody`]).
#[derive(Debug)]
pub struct TableCell;

struct TableCellRenderer;

impl NodeRenderer<TableCell> for TableCellRenderer {
    fn render(
        &self,
        node: &Node,
        _: &TableCell,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        let table_context = context.ext().get_or_insert_default::<TableRenderContext>();
        let tag = if table_context.head { "th" } else { "td" };
        let alignment = table_context
            .alignments
            .get(table_context.index)
            .copied()
            .unwrap_or_default();
        table_context.index += 1;

        let style = match alignment {
            ColumnAlignment::None => None,
            ColumnAlignment::Left => Some("text-align:left"),
            ColumnAlignment::Right => Some("text-align:right"),
            ColumnAlignment::Center => Some("text-align:center"),
        };

        if let Some(style) = style {
            write_html_open_with(output, tag, node.attrs(), [("style", style)]);
        } else {
            write_html_open(output, tag, node.attrs());
        }
        context.render_children(node.id(), output);
        write_html_close(output, tag);
        context.cr(output);
    }
}

fn render_block_container(
    node: &Node,
    context: &mut RenderContext<'_>,
    output: &mut crate::render::Writer,
    tag: &str,
) {
    context.cr(output);
    write_html_open(output, tag, node.attrs());
    context.cr(output);
    context.render_children(node.id(), output);
    context.cr(output);
    write_html_close(output, tag);
    context.cr(output);
}

/// Register GFM table block parsing and HTML/text renderers.
pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<TableScanner>()
        // A table header may look like a code fence, so match tables first.
        .before::<FenceScanner>()
        .before::<BlockquoteScanner>()
        .before::<ListScanner>()
        // A table header wins over a multiline reference definition title,
        // matching the rule order in markdown-it.js.
        .before::<ReferenceScanner>()
        .before::<HeadingScanner>();
    md.add_renderer::<Table, _>("html", TableRenderer);
    md.add_renderer::<TableHead, _>("html", TableHeadRenderer);
    md.add_renderer::<TableBody, _>("html", TableBodyRenderer);
    md.add_renderer::<TableRow, _>("html", TableRowRenderer);
    md.add_renderer::<TableCell, _>("html", TableCellRenderer);
    md.add_renderer::<Table, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<TableHead, _>("text", TransparentRenderer);
    md.add_renderer::<TableBody, _>("text", TransparentRenderer);
    md.add_renderer::<TableRow, _>("text", TableRowTextRenderer);
    md.add_renderer::<TableCell, _>("text", TransparentRenderer);
}

#[doc(hidden)]
pub struct TableScanner;

#[derive(Debug)]
struct RowContent {
    str: String,
    #[cfg(feature = "sourcemap")]
    srcmap: crate::parser::inline::InlineMapping,
}

/// Horizontal alignment of a table column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColumnAlignment {
    /// No explicit alignment (`---`).
    #[default]
    None,
    /// Left-aligned (`:---`).
    Left,
    /// Right-aligned (`---:`).
    Right,
    /// Center-aligned (`:---:`).
    Center,
}

impl TableScanner {
    /// Visit each cell slice in `line`, trimming leading and trailing JS
    /// whitespace and skipping one empty outer cell on each end.
    ///
    /// Passes `(start_offset, raw_slice, escaped_pipes)` to `visit`.
    fn for_each_raw_cell(line: &str, mut visit: impl FnMut(usize, &str, usize) -> ControlFlow<()>) {
        let mut cell_start = 0;
        let mut is_leading = true;
        let mut is_escaped = false;
        let mut escaped_pipes = 0;
        let mut is_first_cell = true;

        for (pos, ch) in line.char_indices() {
            match ch {
                ch if is_leading && is_js_whitespace(ch) => {
                    cell_start = pos + ch.len_utf8();
                }
                '|' => {
                    is_leading = false;
                    if is_escaped {
                        escaped_pipes += 1;
                        is_escaped = false;
                    } else {
                        let slice = line[cell_start..pos].trim_end_matches(is_js_whitespace);
                        let skip_leading_empty = is_first_cell && slice.is_empty();
                        is_first_cell = false;
                        if !skip_leading_empty && visit(cell_start, slice, escaped_pipes).is_break()
                        {
                            return;
                        }
                        cell_start = pos + 1;
                        is_leading = true;
                        escaped_pipes = 0;
                    }
                }
                '\\' => {
                    is_leading = false;
                    is_escaped = true;
                }
                _ => {
                    is_leading = false;
                    is_escaped = false;
                }
            }
        }

        let slice = line[cell_start..].trim_end_matches(is_js_whitespace);
        if !slice.is_empty() {
            let _ = visit(cell_start, slice, escaped_pipes);
        }
    }

    fn unescape_cell(cell_start: usize, slice: &str, escaped_pipes: usize) -> RowContent {
        #[cfg(not(feature = "sourcemap"))]
        let _ = cell_start;
        let mut out = String::with_capacity(slice.len() - escaped_pipes);
        #[cfg(feature = "sourcemap")]
        let mut srcmap = {
            let mut map = Vec::with_capacity(escaped_pipes + 1);
            map.push((0, cell_start));
            map
        };
        let mut segment_start = 0;
        let mut is_escaped = false;

        for (pos, ch) in slice.char_indices() {
            match ch {
                '|' if is_escaped => {
                    out.push_str(&slice[segment_start..pos - 1]);
                    segment_start = pos;
                    #[cfg(feature = "sourcemap")]
                    srcmap.push((out.len(), cell_start + pos));
                    is_escaped = false;
                }
                '\\' => is_escaped = true,
                _ => is_escaped = false,
            }
        }
        out.push_str(&slice[segment_start..]);
        RowContent {
            str: out,
            #[cfg(feature = "sourcemap")]
            srcmap,
        }
    }

    fn scan_row(line: &str) -> Vec<RowContent> {
        let mut result = Vec::new();
        Self::scan_row_into(line, None, &mut result);
        result
    }

    fn scan_row_into(line: &str, max_cells: Option<usize>, result: &mut Vec<RowContent>) {
        result.clear();
        if max_cells == Some(0) {
            return;
        }
        Self::for_each_raw_cell(line, |cell_start, slice, escaped_pipes| {
            let content = if escaped_pipes > 0 {
                Self::unescape_cell(cell_start, slice, escaped_pipes)
            } else {
                RowContent {
                    str: slice.to_owned(),
                    #[cfg(feature = "sourcemap")]
                    srcmap: vec![(0, cell_start)],
                }
            };
            result.push(content);
            if max_cells.is_some_and(|limit| result.len() >= limit) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
    }

    fn count_row_cells(line: &str) -> usize {
        let mut count = 0;
        Self::for_each_raw_cell(line, |_, _, _| {
            count += 1;
            ControlFlow::Continue(())
        });
        count
    }

    fn parse_alignment_cell(cell: &str) -> Option<ColumnAlignment> {
        let (left, cell) = cell.strip_prefix(':').map_or((false, cell), |r| (true, r));
        let (right, cell) = cell.strip_suffix(':').map_or((false, cell), |r| (true, r));

        // only allow '-----' in the remainder
        if cell.is_empty() || cell.bytes().any(|b| b != b'-') {
            return None;
        }

        Some(match (left, right) {
            (false, false) => ColumnAlignment::None,
            (true, false) => ColumnAlignment::Left,
            (false, true) => ColumnAlignment::Right,
            (true, true) => ColumnAlignment::Center,
        })
    }

    fn visit_alignment_row(line: &str, mut on_cell: impl FnMut(ColumnAlignment)) -> Option<usize> {
        // quick check second line, only allow :-| and spaces
        if line.len() < 2
            || line
                .bytes()
                .any(|b| !matches!(b, b'|' | b':' | b'-' | b' ' | b'\t'))
        {
            return None;
        }

        // if first character is '-', then second character must not be a space
        // (due to parsing ambiguity with list)
        if line.starts_with("- ") || line.starts_with("-\t") {
            return None;
        }

        // Strip one optional outer pipe on each side; a table without any
        // columns is not a table (markdown-it#724).
        let rest = line.trim_matches([' ', '\t']);
        let rest = rest.strip_prefix('|').unwrap_or(rest);
        let rest = rest.strip_suffix('|').unwrap_or(rest);
        if rest.is_empty() {
            return None;
        }

        let mut count = 0usize;
        for part in rest.split('|') {
            let cell = part.trim_matches([' ', '\t']);
            let align = Self::parse_alignment_cell(cell)?;
            on_cell(align);
            count += 1;
        }

        Some(count)
    }

    fn scan_alignment_row(line: &str) -> Option<Vec<ColumnAlignment>> {
        let mut result = Vec::new();
        Self::visit_alignment_row(line, |align| result.push(align))?;
        Some(result)
    }

    fn header_lines<'a>(
        line: usize,
        line_max: usize,
        max_indent: i32,
        get_line: impl Fn(usize) -> (&'a str, i32),
    ) -> Option<(&'a str, &'a str)> {
        // should have at least two lines
        if line + 2 > line_max {
            return None;
        }

        let (header, header_indent) = get_line(line);
        if header_indent >= max_indent || !header.contains('|') {
            return None;
        }

        let (align_line, align_indent) = get_line(line + 1);
        if align_indent < 0 || align_indent >= max_indent {
            return None;
        }

        Some((header, align_line))
    }

    fn check_header<'a>(
        line: usize,
        line_max: usize,
        max_indent: i32,
        get_line: impl Fn(usize) -> (&'a str, i32),
    ) -> Option<()> {
        let (header, align_line) = Self::header_lines(line, line_max, max_indent, get_line)?;
        let align_cols = Self::visit_alignment_row(align_line, |_| ())?;
        (Self::count_row_cells(header) == align_cols).then_some(())
    }

    fn scan_header<'a>(
        line: usize,
        line_max: usize,
        max_indent: i32,
        get_line: impl Fn(usize) -> (&'a str, i32),
    ) -> Option<(Vec<RowContent>, Vec<ColumnAlignment>)> {
        let (header, align_line) = Self::header_lines(line, line_max, max_indent, get_line)?;
        let alignments = Self::scan_alignment_row(align_line)?;
        let header_row = Self::scan_row(header);

        // header row must match the delimiter row in the number of cells
        if header_row.len() != alignments.len() {
            return None;
        }

        Some((header_row, alignments))
    }
}

impl BlockRule for TableScanner {
    const NAMES: &'static [&'static str] = &["table", "tables"];
    fn check(state: &mut BlockState<'_>) -> Option<()> {
        if state.document.node(state.node).is::<TableBody>()
            || state.interrupt() == BlockInterrupt::Blockquote
        {
            return None;
        }

        Self::check_header(state.line, state.line_max, state.md.max_indent, |line| {
            (state.get_line(line), state.line_indent(line))
        })
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let (header_row, alignments) =
            Self::scan_header(state.line, state.line_max, state.md.max_indent, |line| {
                (state.get_line(line), state.line_indent(line))
            })?;
        let table_cell_count = header_row.len();
        let table_node = state.document.create_node(Table { alignments });

        let thead_node = state.document.create_node(TableHead);
        #[cfg(feature = "sourcemap")]
        {
            let srcmap = state.get_map(state.line, state.line + 1);
            state.document.node_mut(thead_node).set_srcmap(srcmap);
        }

        let row_node = state.document.create_node(TableRow);
        #[cfg(feature = "sourcemap")]
        {
            let srcmap = state.get_map(state.line, state.line);
            state.document.node_mut(row_node).set_srcmap(srcmap);
        }

        fn add_cell(state: &mut BlockState<'_>, row_node: NodeId, content: RowContent) {
            let RowContent {
                str: cell,
                #[cfg(feature = "sourcemap")]
                srcmap,
            } = content;
            let cell_node = state.document.create_node(TableCell);

            #[cfg(feature = "sourcemap")]
            let start = state.line_offsets[state.line].first_nonspace();
            #[cfg(feature = "sourcemap")]
            if state.records_sourcemap() {
                state.document.node_mut(cell_node).set_srcmap(Some(
                    crate::common::sourcemap::SourcePos::new(
                        start + srcmap.first().unwrap().1,
                        start + srcmap.last().unwrap().1 + cell.len() - srcmap.last().unwrap().0,
                    ),
                ));
            }

            if !cell.is_empty() {
                #[cfg(feature = "sourcemap")]
                let mapping = if state.records_sourcemap() {
                    srcmap
                        .into_iter()
                        .map(|(dst, src)| (dst, src + start))
                        .collect()
                } else {
                    Vec::new()
                };
                #[cfg(not(feature = "sourcemap"))]
                let mapping = crate::parser::inline::InlineMapping;

                let pending = state.pending_inline(cell, mapping);
                state.document.push_child(cell_node, pending);
            }
            state.document.push_child(row_node, cell_node);
        }

        for content in header_row {
            add_cell(state, row_node, content);
        }

        state.document.push_child(thead_node, row_node);
        state.document.push_child(table_node, thead_node);

        let tbody_node = state.document.create_node(TableBody);
        let old_node = std::mem::replace(&mut state.node, tbody_node);

        //
        // Iterate table rows
        //

        let start_line = state.line;
        state.line += 2;
        let mut autocompleted_cells = 0usize;
        let mut body_row = Vec::with_capacity(table_cell_count);

        while state.line < state.line_max {
            //
            // Try to check if table is terminated or continued.
            //
            if state.line_indent(state.line) < 0 {
                break;
            }

            if state.line_indent(state.line) >= state.md.max_indent {
                break;
            }

            // stop if the line is empty
            if state.is_empty(state.line) {
                break;
            }

            // fail if terminating block found
            if state.test_rules_at_line() {
                break;
            }

            let line = state.get_line(state.line);
            // markdown-it.js breaks the body on `!lineText.trim()`, which is
            // broader than `state.is_empty` (ASCII spaces and tabs only).
            if is_js_blank(line) {
                break;
            }
            #[cfg(feature = "sourcemap")]
            let line_len = line.len();

            Self::scan_row_into(line, Some(table_cell_count), &mut body_row);
            let missing_cells = table_cell_count - body_row.len();
            let Some(total_autocompleted_cells) = autocompleted_cells.checked_add(missing_cells)
            else {
                break;
            };
            if total_autocompleted_cells > MAX_AUTOCOMPLETED_CELLS {
                break;
            }
            autocompleted_cells = total_autocompleted_cells;

            let row_node = state.document.create_node(TableRow);

            #[cfg(feature = "sourcemap")]
            {
                let srcmap = state.get_map(state.line, state.line);
                state.document.node_mut(row_node).set_srcmap(srcmap);
            }

            for content in body_row.drain(..) {
                add_cell(state, row_node, content);
            }
            for _ in 0..missing_cells {
                add_cell(
                    state,
                    row_node,
                    RowContent {
                        str: String::new(),
                        #[cfg(feature = "sourcemap")]
                        srcmap: vec![(0, line_len)],
                    },
                );
            }

            state.document.push_child(state.node, row_node);
            state.line += 1;
        }

        let tbody_node = std::mem::replace(&mut state.node, old_node);
        if !state.document.node(tbody_node).children().is_empty() {
            #[cfg(feature = "sourcemap")]
            {
                let srcmap = state.get_map(start_line + 2, state.line - 1);
                state.document.node_mut(tbody_node).set_srcmap(srcmap);
            }

            state.document.push_child(table_node, tbody_node);
        } else {
            state.document.discard_node(tbody_node);
        }

        let line_count = state.line - start_line;
        state.line = start_line;
        Some((Some(table_node), line_count))
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_AUTOCOMPLETED_CELLS, TableScanner};

    #[test]
    fn tables_take_precedence_over_multiline_reference_definitions() {
        let md = crate::MarkdownIt::with_preset(crate::presets::Preset::MarkdownItDefault);
        assert_eq!(
            md.render("[r]: /u \"a | b\n--- | ---\nx | y\"\n\n[r]"),
            concat!(
                "<table>\n<thead>\n<tr>\n<th>[r]: /u &quot;a</th>\n<th>b</th>\n",
                "</tr>\n</thead>\n<tbody>\n<tr>\n<td>x</td>\n<td>y&quot;</td>\n",
                "</tr>\n</tbody>\n</table>\n<p>[r]</p>\n",
            ),
        );
        assert_eq!(
            md.render("[r]: /u \"a | b\nx | y\"\n\n[r]"),
            "<p><a href=\"/u\" title=\"a | b\nx | y\">r</a></p>\n",
        );
    }

    #[test]
    fn tables_take_precedence_over_blockquote_markers_in_headers() {
        for tables_first in [false, true] {
            let mut md = crate::MarkdownIt::empty();
            if tables_first {
                super::add(&mut md);
            }
            crate::plugins::cmark::add(&mut md);
            if !tables_first {
                super::add(&mut md);
            }
            for (source, expected) in [
                (
                    ">|\n:-",
                    "<table>\n<thead>\n<tr>\n<th style=\"text-align:left\">&gt;</th>\n</tr>\n</thead>\n</table>\n",
                ),
                (
                    "> a |\n---|\n",
                    "<table>\n<thead>\n<tr>\n<th>&gt; a</th>\n</tr>\n</thead>\n</table>\n",
                ),
                (
                    "> a |\n> ---|\n",
                    "<blockquote>\n<table>\n<thead>\n<tr>\n<th>a</th>\n</tr>\n</thead>\n</table>\n</blockquote>\n",
                ),
                (
                    "> ordinary quote",
                    "<blockquote>\n<p>ordinary quote</p>\n</blockquote>\n",
                ),
            ] {
                assert_eq!(
                    md.render(source),
                    expected,
                    "{source:?}, tables_first={tables_first}"
                );
            }
        }
    }

    #[test]
    fn should_split_cells() {
        assert_eq!(TableScanner::scan_row("").len(), 0);
        assert_eq!(TableScanner::scan_row("a").len(), 1);
        assert_eq!(TableScanner::scan_row("a | b").len(), 2);
        assert_eq!(TableScanner::scan_row("a | b | c").len(), 3);
    }

    #[test]
    fn should_ignore_leading_trailing_empty_cells() {
        assert_eq!(TableScanner::scan_row("foo | bar").len(), 2);
        assert_eq!(TableScanner::scan_row("foo | bar |").len(), 2);
        assert_eq!(TableScanner::scan_row("| foo | bar").len(), 2);
        assert_eq!(TableScanner::scan_row("| foo | bar |").len(), 2);
        assert_eq!(TableScanner::scan_row("| | foo | bar | |").len(), 4);
        assert_eq!(TableScanner::scan_row("|").len(), 0);
        assert_eq!(TableScanner::scan_row("||").len(), 1);
    }

    #[test]
    fn should_trim_cell_content() {
        assert_eq!(TableScanner::scan_row("|foo|")[0].str, "foo");
        assert_eq!(TableScanner::scan_row("| foo |")[0].str, "foo");
        assert_eq!(TableScanner::scan_row("|\tfoo\t|")[0].str, "foo");
        assert_eq!(TableScanner::scan_row("| \t foo \t |")[0].str, "foo");
    }

    #[test]
    fn table_whitespace_matches_javascript_trim() {
        let md = crate::MarkdownIt::with_preset(crate::presets::Preset::MarkdownItDefault);
        let source =
            "\u{feff}| x\u{2028} | y |\n| --- | --- |\n| body\u{a0} | \u{85} |\n\u{feff}\nplain";
        assert_eq!(
            md.render(source),
            concat!(
                "<table>\n<thead>\n<tr>\n<th>x</th>\n<th>y</th>\n</tr>\n</thead>\n",
                "<tbody>\n<tr>\n<td>body</td>\n<td>\u{85}</td>\n</tr>\n</tbody>\n",
                "</table>\n<p>\u{feff}\nplain</p>\n",
            ),
        );
    }

    #[test]
    fn should_process_backslash_escapes() {
        assert_eq!(
            TableScanner::scan_row(r#"| foo\bar |"#)[0].str,
            r#"foo\bar"#
        );
        assert_eq!(
            TableScanner::scan_row(r#"| foo\|bar |"#)[0].str,
            r#"foo|bar"#
        );
        assert_eq!(
            TableScanner::scan_row(r#"| foo\\|bar |"#)[0].str,
            r#"foo\|bar"#
        );
        assert_eq!(
            TableScanner::scan_row(r#"| foo\\\|bar |"#)[0].str,
            r#"foo\\|bar"#
        );
        assert_eq!(
            TableScanner::scan_row(r#"| foo\\\\|bar |"#)[0].str,
            r#"foo\\\|bar"#
        );
    }

    #[test]
    #[cfg(feature = "sourcemap")]
    fn should_trim_cell_content_srcmaps() {
        let row = TableScanner::scan_row("| foo | \tbar\t |");
        assert_eq!(row[0].str, "foo");
        assert_eq!(row[0].srcmap, vec![(0, 2)]);
        assert_eq!(row[1].str, "bar");
        assert_eq!(row[1].srcmap, vec![(0, 9)]);

        let row = TableScanner::scan_row("\u{feff}| \u{a0}foo\\|bar\u{2028} |");
        assert_eq!(row[0].str, "foo|bar");
        assert_eq!(row[0].srcmap, vec![(0, 7), (3, 11)]);
    }

    #[test]
    #[cfg(feature = "sourcemap")]
    fn should_process_backslash_escapes_srcmaps() {
        let row = TableScanner::scan_row(r#"|  foo\\|bar\\\|baz\  |"#);
        assert_eq!(row[0].str, r#"foo\|bar\\|baz\"#);
        assert_eq!(row[0].srcmap, vec![(0, 3), (4, 8), (10, 15)]);
    }

    #[test]
    fn require_pipe_in_header_row() {
        let md = &mut crate::MarkdownIt::empty();
        crate::plugins::extra::tables::add(md);
        let html = md.render("foo\n---\nbar");
        assert_eq!(html.trim(), "foo\n---\nbar");
        let html = md.render("|foo\n---\nbar");
        assert!(html.trim().starts_with("<table"));
        let html = md.render("foo\n|---\nbar");
        assert_eq!(html.trim(), "foo\n|---\nbar");
        let html = md.render("foo\n:---\nbar");
        assert_eq!(html.trim(), "foo\n:---\nbar");
        let html = md.render("|foo\n|---\nbar");
        assert!(html.trim().starts_with("<table"));
        let html = md.render("|foo\n:---\nbar");
        assert!(html.trim().starts_with("<table"));
    }

    #[test]
    fn should_limit_autocompleted_cells() {
        let column_count = 257;
        let missing_cells_per_row = column_count - 1;
        let accepted_rows = MAX_AUTOCOMPLETED_CELLS / missing_cells_per_row;
        let body_row_count = accepted_rows + 2;

        let src = format!(
            "{}\n{}\n{}",
            "x|".repeat(column_count),
            "-|".repeat(column_count),
            "x|\n".repeat(body_row_count),
        );

        let mut md = crate::MarkdownIt::empty();
        crate::plugins::cmark::add(&mut md);
        crate::plugins::extra::tables::add(&mut md);
        let html = md.render(&src);

        assert_eq!(html.matches("<td>").count(), column_count * accepted_rows);
        assert!(html.ends_with("<p>x|\nx|</p>\n"));
    }

    #[test]
    fn escaped_cells_use_exact_text_and_mapping_capacity() {
        let row = TableScanner::scan_row(r"| 中\|\|x | plain | a\|b  ");
        assert_eq!(row.len(), 3);
        assert_eq!(row[0].str, "中||x");
        assert_eq!(row[1].str, "plain");
        assert_eq!(row[2].str, "a|b");
        for cell in &row {
            assert_eq!(cell.str.capacity(), cell.str.len());
            #[cfg(feature = "sourcemap")]
            assert_eq!(cell.srcmap.capacity(), cell.srcmap.len());
        }
        #[cfg(feature = "sourcemap")]
        assert_eq!(row[0].srcmap, [(0, 2), (3, 6), (4, 8)]);
    }

    #[test]
    fn scan_row_into_uses_exact_cell_capacity_and_respects_max_cells() {
        let mut row = Vec::with_capacity(2);
        TableScanner::scan_row_into("x | y   ", Some(2), &mut row);
        assert_eq!(row.len(), 2);
        assert_eq!(row[0].str, "x");
        assert_eq!(row[1].str, "y");
        assert_eq!(row[0].str.capacity(), row[0].str.len());
        assert_eq!(row[1].str.capacity(), row[1].str.len());

        let wide = format!("| a | b |{}", "x|".repeat(5_000));
        TableScanner::scan_row_into(&wide, Some(2), &mut row);
        assert_eq!(row.len(), 2);
        assert_eq!(row.capacity(), 2);
        assert_eq!(row[0].str, "a");
        assert_eq!(row[1].str, "b");
    }
}
