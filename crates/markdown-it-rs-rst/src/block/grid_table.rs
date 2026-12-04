//! `.rst` grid tables (`+---+---+` / `| a | b |`) with full nested block cells.

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};
use unicode_width::UnicodeWidthChar;

use super::line_block::LineBlockScanner;
use crate::render_util::{PlainTextBlockRenderer, write_close_tag, write_open_tag};

/// A `.rst` table (`<table>`).
#[derive(Debug, Clone)]
pub struct Table;

/// Optional table caption (`<caption>`).
#[derive(Debug, Clone)]
pub struct TableCaption {
    pub text: String,
}

/// Table header section (`<thead>`).
#[derive(Debug, Clone)]
pub struct TableHead;

/// Table body section (`<tbody>`).
#[derive(Debug, Clone)]
pub struct TableBody;

/// Table row (`<tr>`).
#[derive(Debug, Clone)]
pub struct TableRow;

/// Table cell (`<th>` or `<td>`).
#[derive(Debug, Clone)]
pub struct TableCell {
    pub is_header: bool,
    pub colspan: usize,
    pub rowspan: usize,
}

impl TableCell {
    pub fn new(is_header: bool) -> Self {
        Self {
            is_header,
            colspan: 1,
            rowspan: 1,
        }
    }
}

struct ContainerTagRenderer(&'static str);

impl<T: markdown_it::document::NodeValue> NodeRenderer<T> for ContainerTagRenderer {
    fn render(&self, node: &Node, _: &T, context: &mut RenderContext<'_>, output: &mut Writer) {
        context.cr(output);
        write_open_tag(output, self.0, node.attrs(), &[]);
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, self.0);
        context.cr(output);
    }
}

struct TableCellHtmlRenderer;

impl NodeRenderer<TableCell> for TableCellHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        cell: &TableCell,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        let tag = if cell.is_header { "th" } else { "td" };
        let colspan_str;
        let rowspan_str;
        let mut extra: Vec<(&str, &str)> = Vec::new();
        if cell.colspan > 1 {
            colspan_str = cell.colspan.to_string();
            extra.push(("colspan", &colspan_str));
        }
        if cell.rowspan > 1 {
            rowspan_str = cell.rowspan.to_string();
            extra.push(("rowspan", &rowspan_str));
        }
        context.cr(output);
        write_open_tag(output, tag, node.attrs(), &extra);
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, tag);
        context.cr(output);
    }
}

/// A single line of a grid table indexed by monospace display column.
struct GridLine<'a> {
    raw: &'a str,
    /// Maps each display column `0..width` to `(byte_offset, char)` if a character
    /// begins at that column, or `None` if it is the trailing column of a wide char.
    cols: Vec<Option<(usize, char)>>,
}

impl<'a> GridLine<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let raw = line.trim_end();
        if raw.is_empty() {
            return None;
        }
        let mut cols = Vec::with_capacity(raw.len());
        for (byte_idx, ch) in raw.char_indices() {
            let w = UnicodeWidthChar::width(ch).unwrap_or(0);
            if w == 0 {
                // Combining characters attach to the preceding column.
                continue;
            }
            cols.push(Some((byte_idx, ch)));
            for _ in 1..w {
                cols.push(None);
            }
        }
        (!cols.is_empty()).then_some(Self { raw, cols })
    }

    fn width(&self) -> usize {
        self.cols.len()
    }

    fn char_at(&self, col: usize) -> Option<char> {
        self.cols.get(col)?.map(|(_, ch)| ch)
    }

    fn byte_at(&self, col: usize) -> Option<(usize, char)> {
        *self.cols.get(col)?
    }

    fn slice_between(&self, left_col: usize, right_col: usize) -> Option<&'a str> {
        let (lb, lch) = self.byte_at(left_col)?;
        let (rb, rch) = self.byte_at(right_col)?;
        if !matches!(lch, '|' | '+') || !matches!(rch, '|' | '+') || lb + 1 > rb {
            return None;
        }
        Some(&self.raw[lb + 1..rb])
    }
}

/// Check if a line is a full horizontal border (`+---+---+` or `+===+===+`),
/// returning `Some(is_header_sep)`.
fn classify_full_border(line: &str) -> Option<bool> {
    let trimmed = line.trim_end();
    if !trimmed.starts_with('+') || !trimmed.ends_with('+') {
        return None;
    }
    let mut fill_char: Option<char> = None;
    let mut segment_len = 0usize;
    let mut plus_count = 0usize;

    for ch in trimmed.chars() {
        if ch == '+' {
            if plus_count > 0 && segment_len == 0 {
                return None;
            }
            plus_count += 1;
            segment_len = 0;
        } else if ch == '-' || ch == '=' {
            match fill_char {
                None => fill_char = Some(ch),
                Some(prev) if prev != ch => return None,
                Some(_) => {}
            }
            segment_len += 1;
        } else {
            return None;
        }
    }

    if plus_count < 2 || fill_char.is_none() {
        return None;
    }
    Some(fill_char == Some('='))
}

fn is_horiz_char(ch: Option<char>) -> bool {
    matches!(ch, Some('-' | '='))
}

fn is_horiz_edge(gl: &GridLine<'_>, left: usize, right: usize) -> bool {
    if gl.char_at(left) != Some('+') || gl.char_at(right) != Some('+') {
        return false;
    }
    (left + 1..right).all(|col| matches!(gl.char_at(col), Some('-' | '=' | '+')))
}

fn is_vert_char(ch: Option<char>) -> bool {
    matches!(ch, Some('|' | '+'))
}

fn dedent_cell_lines(lines: &[String]) -> String {
    let min_indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.bytes().take_while(|&b| b == b' ').count())
        .min()
        .unwrap_or(0);

    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed_end = line.trim_end();
        if trimmed_end.len() >= min_indent {
            out.push_str(&trimmed_end[min_indent..]);
        }
    }
    out
}

struct ParsedCell {
    src: String,
    colspan: usize,
    rowspan: usize,
}

struct ParsedGridTable {
    head_rows: Vec<Vec<ParsedCell>>,
    body_rows: Vec<Vec<ParsedCell>>,
    consumed: usize,
}

struct RawCell {
    top: usize,
    left: usize,
    bottom: usize,
    right: usize,
    src: String,
}

fn scan_grid_table(state: &BlockState<'_>) -> Option<ParsedGridTable> {
    let start = state.line();
    if state.line_indent(start) != 0 {
        return None;
    }
    if classify_full_border(state.get_line(start)) != Some(false) {
        return None;
    }
    let first_grid = GridLine::parse(state.get_line(start))?;
    let width = first_grid.width();
    if width < 3 {
        return None;
    }

    let mut grid_lines: Vec<GridLine<'_>> = vec![first_grid];
    let mut cursor = start + 1;
    let mut prev_was_full_dash = true;

    while cursor < state.line_max() {
        if state.is_empty(cursor) || state.line_indent(cursor) != 0 {
            break;
        }
        let raw_line = state.get_line(cursor);
        let full_border = classify_full_border(raw_line);
        if prev_was_full_dash && full_border == Some(false) {
            // Back-to-back grid tables without blank line: end the first table here.
            break;
        }
        let Some(gl) = GridLine::parse(raw_line) else {
            break;
        };
        if gl.width() != width
            || !is_vert_char(gl.char_at(0))
            || !is_vert_char(gl.char_at(width - 1))
        {
            break;
        }
        prev_was_full_dash = full_border == Some(false);
        grid_lines.push(gl);
        cursor += 1;
    }

    // Trim back to the last full `-` bottom border.
    while grid_lines.len() >= 3
        && classify_full_border(grid_lines.last().unwrap().raw) != Some(false)
    {
        grid_lines.pop();
    }
    if grid_lines.len() < 3 || classify_full_border(grid_lines.last().unwrap().raw) != Some(false) {
        return None;
    }

    let num_lines = grid_lines.len();
    let consumed = num_lines;

    // Locate optional header separator (`+===+===+`), at most one, strictly interior.
    let mut header_sep_row: Option<usize> = None;
    for (r, gl) in grid_lines.iter().enumerate() {
        if classify_full_border(gl.raw) == Some(true) {
            if r == 0 || r == num_lines - 1 || header_sep_row.is_some() {
                return None;
            }
            header_sep_row = Some(r);
        }
    }

    // Trace all rectangular cells from top-left `+` corners.
    let row_units = num_lines - 1;
    let col_units = width - 1;
    let mut covered = vec![false; row_units * col_units];
    let mut raw_cells: Vec<RawCell> = Vec::new();

    for top in 0..num_lines - 1 {
        for left in 0..width - 1 {
            if grid_lines[top].char_at(left) != Some('+')
                || !is_horiz_char(grid_lines[top].char_at(left + 1))
                || !is_vert_char(grid_lines[top + 1].char_at(left))
            {
                continue;
            }

            // Scan right along `top` to find the top-right corner with a downward wall.
            let mut right = None;
            let mut c = left + 1;
            while c < width {
                match grid_lines[top].char_at(c) {
                    Some('+') if is_vert_char(grid_lines[top + 1].char_at(c)) => {
                        right = Some(c);
                        break;
                    }
                    Some('-' | '=' | '+') => c += 1,
                    _ => return None,
                }
            }
            let right = right?;
            if right < left + 2 {
                return None;
            }

            // Scan down along `right` to find the bottom-right corner with a complete bottom edge.
            let mut bottom = None;
            let mut r = top + 1;
            while r < num_lines {
                match grid_lines[r].char_at(right) {
                    Some('+') if is_horiz_edge(&grid_lines[r], left, right) => {
                        bottom = Some(r);
                        break;
                    }
                    Some('|' | '+') => r += 1,
                    _ => return None,
                }
            }
            let bottom = bottom?;
            if bottom < top + 2 {
                return None;
            }

            // Verify left edge (`top..=bottom`).
            if grid_lines[top + 1..bottom]
                .iter()
                .any(|gl| !is_vert_char(gl.char_at(left)))
            {
                return None;
            }

            // Cells may not span across the header separator.
            if let Some(sep) = header_sep_row
                && top < sep
                && bottom > sep
            {
                return None;
            }

            // Mark grid coverage and reject overlapping cells.
            for row in top..bottom {
                for col in left..right {
                    let idx = row * col_units + col;
                    if covered[idx] {
                        return None;
                    }
                    covered[idx] = true;
                }
            }

            let mut cell_lines = Vec::with_capacity(bottom - top - 1);
            for gl in &grid_lines[top + 1..bottom] {
                let piece = gl.slice_between(left, right)?;
                cell_lines.push(piece.to_owned());
            }

            raw_cells.push(RawCell {
                top,
                left,
                bottom,
                right,
                src: dedent_cell_lines(&cell_lines),
            });
        }
    }

    if raw_cells.is_empty() || covered.iter().any(|&c| !c) {
        return None;
    }

    let mut row_edges: Vec<usize> = Vec::new();
    let mut col_edges: Vec<usize> = Vec::new();
    for cell in &raw_cells {
        row_edges.push(cell.top);
        row_edges.push(cell.bottom);
        col_edges.push(cell.left);
        col_edges.push(cell.right);
    }
    row_edges.sort_unstable();
    row_edges.dedup();
    col_edges.sort_unstable();
    col_edges.dedup();

    let total_rows = row_edges.len().checked_sub(1)?;
    let mut grouped: Vec<Vec<(usize, ParsedCell)>> = (0..total_rows).map(|_| Vec::new()).collect();

    for cell in raw_cells {
        let r0 = row_edges.binary_search(&cell.top).ok()?;
        let r1 = row_edges.binary_search(&cell.bottom).ok()?;
        let c0 = col_edges.binary_search(&cell.left).ok()?;
        let c1 = col_edges.binary_search(&cell.right).ok()?;
        grouped[r0].push((
            c0,
            ParsedCell {
                src: cell.src,
                colspan: c1 - c0,
                rowspan: r1 - r0,
            },
        ));
    }

    let mut head_rows = Vec::new();
    let mut body_rows = Vec::new();
    for (r_idx, mut row) in grouped.into_iter().enumerate() {
        row.sort_by_key(|(c0, _)| *c0);
        let cells: Vec<ParsedCell> = row.into_iter().map(|(_, c)| c).collect();
        if let Some(sep) = header_sep_row
            && row_edges[r_idx] < sep
        {
            head_rows.push(cells);
        } else {
            body_rows.push(cells);
        }
    }

    Some(ParsedGridTable {
        head_rows,
        body_rows,
        consumed,
    })
}

/// Block rule for `.rst` grid tables.
pub struct GridTableScanner;

impl BlockRule for GridTableScanner {
    const MARKERS: &'static [char] = &['+'];
    const NAMES: &'static [&'static str] = &["rst_grid_table"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        scan_grid_table(state).map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let parsed = scan_grid_table(state)?;
        let table = state.document.create_node(Table);

        if !parsed.head_rows.is_empty() {
            let thead = state.document.create_node(TableHead);
            for row_cells in parsed.head_rows {
                let tr = state.document.create_node(TableRow);
                for parsed_cell in row_cells {
                    let cell = state.document.create_node(TableCell {
                        is_header: true,
                        colspan: parsed_cell.colspan,
                        rowspan: parsed_cell.rowspan,
                    });
                    let _ = state.tokenize_nested_str(cell, &parsed_cell.src);
                    state.document.push_child(tr, cell);
                }
                state.document.push_child(thead, tr);
            }
            state.document.push_child(table, thead);
        }

        if !parsed.body_rows.is_empty() {
            let tbody = state.document.create_node(TableBody);
            for row_cells in parsed.body_rows {
                let tr = state.document.create_node(TableRow);
                for parsed_cell in row_cells {
                    let cell = state.document.create_node(TableCell {
                        is_header: false,
                        colspan: parsed_cell.colspan,
                        rowspan: parsed_cell.rowspan,
                    });
                    let _ = state.tokenize_nested_str(cell, &parsed_cell.src);
                    state.document.push_child(tr, cell);
                }
                state.document.push_child(tbody, tr);
            }
            state.document.push_child(table, tbody);
        }

        Some((Some(table), parsed.consumed))
    }
}

struct TableCaptionHtmlRenderer;

impl NodeRenderer<TableCaption> for TableCaptionHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        caption: &TableCaption,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "caption", node.attrs(), &[]);
        output.write_str(&markdown_it::render::escape_html(&caption.text));
        write_close_tag(output, "caption");
        context.cr(output);
    }
}

struct TableCaptionTextRenderer;

impl NodeRenderer<TableCaption> for TableCaptionTextRenderer {
    fn render(
        &self,
        _: &Node,
        caption: &TableCaption,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        output.write_str(&caption.text);
        context.cr(output);
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<GridTableScanner>()
        .after::<LineBlockScanner>();
    md.add_renderer::<Table, _>("html", ContainerTagRenderer("table"));
    md.add_renderer::<Table, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<TableCaption, _>("html", TableCaptionHtmlRenderer);
    md.add_renderer::<TableCaption, _>("text", TableCaptionTextRenderer);
    md.add_renderer::<TableHead, _>("html", ContainerTagRenderer("thead"));
    md.add_renderer::<TableHead, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<TableBody, _>("html", ContainerTagRenderer("tbody"));
    md.add_renderer::<TableBody, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<TableRow, _>("html", ContainerTagRenderer("tr"));
    md.add_renderer::<TableRow, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<TableCell, _>("html", TableCellHtmlRenderer);
    md.add_renderer::<TableCell, _>("text", PlainTextBlockRenderer);
}
