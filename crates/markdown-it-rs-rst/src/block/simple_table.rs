//! `.rst` simple tables (`===  ===  ===`).

use markdown_it::MarkdownIt;
use markdown_it::document::NodeId;
use markdown_it::parser::block::{BlockRule, BlockState};
use unicode_width::UnicodeWidthChar;

use super::grid_table::{GridTableScanner, Table, TableBody, TableCell, TableHead, TableRow};

/// Parse a simple-table border line (`=====  =====  =======`), returning the
/// character-index `(start, end)` span of each `=` group.
/// Requires at least two columns to distinguish from headings and transitions.
fn parse_simple_border(line: &str) -> Option<Vec<(usize, usize)>> {
    let trimmed = line.trim_end();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b == b'=' || b == b' ') {
        return None;
    }

    let mut spans = Vec::new();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i] == b'=' {
            i += 1;
        }
        if i > start {
            spans.push((start, i));
        }
    }

    (spans.len() >= 2).then_some(spans)
}

/// Slice a content line into column strings using display-width column spans.
/// The last column extends to the end of the line (per `.rst` simple-table rules).
fn slice_simple_row(line: &str, spans: &[(usize, usize)]) -> Vec<String> {
    let trimmed = line.trim_end();
    let last_col = spans.len() - 1;
    let mut cols: Vec<String> = vec![String::new(); spans.len()];
    let mut display_col = 0usize;

    for ch in trimmed.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        for (idx, &(start, end)) in spans.iter().enumerate() {
            if display_col >= start && (idx == last_col || display_col < end) {
                cols[idx].push(ch);
                break;
            }
        }
        display_col += w;
    }

    for cell in &mut cols {
        *cell = cell.trim().to_owned();
    }
    cols
}

struct ParsedSimpleTable {
    head_rows: Vec<Vec<String>>,
    body_rows: Vec<Vec<String>>,
    consumed: usize,
}

fn scan_simple_table(state: &BlockState<'_>) -> Option<ParsedSimpleTable> {
    let start = state.line();
    if state.line_indent(start) != 0 {
        return None;
    }
    let spans = parse_simple_border(state.get_line(start))?;

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut header_split: Option<usize> = None;
    let mut cursor = start + 1;

    while cursor < state.line_max() {
        if state.is_empty(cursor) {
            cursor += 1;
            continue;
        }
        if state.line_indent(cursor) < 0 {
            return None;
        }

        let raw_line = state.get_line(cursor);
        if state.line_indent(cursor) == 0
            && let Some(border) = parse_simple_border(raw_line)
            && border == spans
        {
            if rows.is_empty() {
                return None;
            }
            cursor += 1;
            // If this is the first interior border and another non-empty line follows
            // before a closing border, treat it as the header/body divider.
            if header_split.is_none() {
                let mut probe = cursor;
                while probe < state.line_max() && state.is_empty(probe) {
                    probe += 1;
                }
                if probe < state.line_max() {
                    // Check if a closing matching border exists ahead before an unindented blank break.
                    let mut closing = None;
                    let mut scan = probe;
                    while scan < state.line_max() {
                        if state.is_empty(scan) {
                            scan += 1;
                            continue;
                        }
                        if state.line_indent(scan) == 0
                            && parse_simple_border(state.get_line(scan)).as_ref() == Some(&spans)
                        {
                            closing = Some(scan);
                            break;
                        }
                        if state.line_indent(scan) < 0 {
                            break;
                        }
                        scan += 1;
                    }
                    if closing.is_some() {
                        header_split = Some(rows.len());
                        continue;
                    }
                }
            }

            let (head_rows, body_rows) = match header_split {
                Some(split) => {
                    let body = rows.split_off(split);
                    (rows, body)
                }
                None => (Vec::new(), rows),
            };
            return Some(ParsedSimpleTable {
                head_rows,
                body_rows,
                consumed: cursor - start,
            });
        }

        // Preserve leading spaces on indented continuation lines by using `get_lines`.
        let (full_line, _) = state.get_lines(cursor, cursor + 1, state.block_indent(), false);
        let slices = slice_simple_row(&full_line, &spans);
        // Continuation line: first column is blank and a previous row exists -> append to previous row.
        if slices[0].is_empty() && !rows.is_empty() {
            let prev = rows.last_mut().unwrap();
            for (cell, cont) in prev.iter_mut().zip(slices) {
                if !cont.is_empty() {
                    if !cell.is_empty() {
                        cell.push('\n');
                    }
                    cell.push_str(&cont);
                }
            }
        } else {
            rows.push(slices);
        }
        cursor += 1;
    }

    None
}

/// Block rule recognizing `.rst` simple tables.
pub struct SimpleTableScanner;

impl BlockRule for SimpleTableScanner {
    const MARKERS: &'static [char] = &['='];
    const NAMES: &'static [&'static str] = &["rst_simple_table"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        scan_simple_table(state).map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let parsed = scan_simple_table(state)?;
        let table = state.document.create_node(Table);

        if !parsed.head_rows.is_empty() {
            let thead = state.document.create_node(TableHead);
            for row_cells in parsed.head_rows {
                let tr = state.document.create_node(TableRow);
                for cell_src in row_cells {
                    let cell = state.document.create_node(TableCell::new(true));
                    if !cell_src.is_empty() {
                        let _ = state.tokenize_nested_str(cell, &cell_src);
                    }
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
                for cell_src in row_cells {
                    let cell = state.document.create_node(TableCell::new(false));
                    if !cell_src.is_empty() {
                        let _ = state.tokenize_nested_str(cell, &cell_src);
                    }
                    state.document.push_child(tr, cell);
                }
                state.document.push_child(tbody, tr);
            }
            state.document.push_child(table, tbody);
        }

        Some((Some(table), parsed.consumed))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<SimpleTableScanner>()
        .after::<GridTableScanner>();
}
