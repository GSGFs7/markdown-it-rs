//! `.rst` bullet lists (`* `, `- `, `+ `) and enumerated lists (`1. `, `1) `, `(1) `, `#. `, `a. `).

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::explicit::ExplicitMarkupScanner;
use crate::render_util::{PlainTextBlockRenderer, write_close_tag, write_open_tag};

/// Unordered `.rst` bullet list (`<ul>`).
#[derive(Debug, Clone)]
pub struct BulletList {
    pub marker: char,
}

/// Enumerated `.rst` list (`<ol>`).
#[derive(Debug, Clone)]
pub struct EnumeratedList {
    pub start: u32,
    pub enum_type: EnumType,
}

/// Enumerator numbering style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnumType {
    Arabic,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

/// A single item inside [`BulletList`] or [`EnumeratedList`] (`<li>`).
#[derive(Debug, Clone)]
pub struct ListItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Bullet(char),
    Enumerated {
        enum_type: Option<EnumType>,
        suffix: EnumFormat,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnumFormat {
    Period,
    RightParen,
    Parens,
}

struct MarkerMatch {
    kind: ListKind,
    start_value: Option<u32>,
    /// Bytes to strip from `get_line(line)` (marker + spaces/tabs after marker).
    prefix_bytes: usize,
    /// Column width of `prefix_bytes` relative to the marker start.
    prefix_cols: usize,
    /// Whether the first line has content after the marker.
    has_inline_content: bool,
}

fn parse_bullet_marker(line: &str) -> Option<MarkerMatch> {
    let mut chars = line.chars();
    let marker @ ('*' | '-' | '+') = chars.next()? else {
        return None;
    };
    let rest = &line[marker.len_utf8()..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let ws_bytes = rest
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    let prefix_bytes = marker.len_utf8() + ws_bytes;
    let prefix_cols = 1 + ws_bytes.max(1);
    Some(MarkerMatch {
        kind: ListKind::Bullet(marker),
        start_value: None,
        prefix_bytes,
        prefix_cols,
        has_inline_content: prefix_bytes < line.len(),
    })
}

fn to_roman_upper(mut value: u32) -> String {
    const TABLE: &[(u32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(num, sym) in TABLE {
        while value >= num {
            out.push_str(sym);
            value -= num;
        }
    }
    out
}

fn parse_roman(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 15 {
        return None;
    }
    let mut total = 0u32;
    let mut prev = 0u32;
    for b in s.bytes().rev() {
        let val = match b.to_ascii_uppercase() {
            b'I' => 1,
            b'V' => 5,
            b'X' => 10,
            b'L' => 50,
            b'C' => 100,
            b'D' => 500,
            b'M' => 1000,
            _ => return None,
        };
        if val < prev {
            total = total.checked_sub(val)?;
        } else {
            total = total.checked_add(val)?;
            prev = val;
        }
    }
    if total == 0 || total > 3999 {
        return None;
    }
    (to_roman_upper(total) == s.to_ascii_uppercase()).then_some(total)
}

fn parse_enum_marker(line: &str, expected: Option<EnumType>) -> Option<MarkerMatch> {
    let (format, inner, marker_len) = if let Some(rest) = line.strip_prefix('(') {
        let close = rest.find(')')?;
        (EnumFormat::Parens, &rest[..close], 1 + close + 1)
    } else if let Some(dot) = line.find('.') {
        (EnumFormat::Period, &line[..dot], dot + 1)
    } else {
        let rparen = line.find(')')?;
        (EnumFormat::RightParen, &line[..rparen], rparen + 1)
    };

    if inner.is_empty() || inner.len() > 15 {
        return None;
    }

    let after = &line[marker_len..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }

    let (enum_type, start_value) = if inner == "#" {
        (None, None)
    } else if inner.bytes().all(|b| b.is_ascii_digit()) {
        let value = inner.parse::<u32>().ok()?;
        (Some(EnumType::Arabic), Some(value))
    } else if matches!(expected, Some(EnumType::LowerRoman))
        && inner.bytes().all(|b| b.is_ascii_lowercase())
        && let Some(val) = parse_roman(inner)
    {
        (Some(EnumType::LowerRoman), Some(val))
    } else if matches!(expected, Some(EnumType::UpperRoman))
        && inner.bytes().all(|b| b.is_ascii_uppercase())
        && let Some(val) = parse_roman(inner)
    {
        (Some(EnumType::UpperRoman), Some(val))
    } else if inner.len() == 1 {
        let b = inner.as_bytes()[0];
        if b == b'i' && !matches!(expected, Some(EnumType::LowerAlpha)) {
            (Some(EnumType::LowerRoman), Some(1))
        } else if b == b'I' && !matches!(expected, Some(EnumType::UpperAlpha)) {
            (Some(EnumType::UpperRoman), Some(1))
        } else if b.is_ascii_lowercase() {
            (Some(EnumType::LowerAlpha), Some(u32::from(b - b'a') + 1))
        } else if b.is_ascii_uppercase() {
            (Some(EnumType::UpperAlpha), Some(u32::from(b - b'A') + 1))
        } else {
            return None;
        }
    } else if inner.bytes().all(|b| b.is_ascii_lowercase())
        && let Some(val) = parse_roman(inner)
    {
        (Some(EnumType::LowerRoman), Some(val))
    } else if inner.bytes().all(|b| b.is_ascii_uppercase())
        && let Some(val) = parse_roman(inner)
    {
        (Some(EnumType::UpperRoman), Some(val))
    } else {
        return None;
    };

    let ws_bytes = after
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    let prefix_bytes = marker_len + ws_bytes;
    let prefix_cols = marker_len + ws_bytes.max(1);

    Some(MarkerMatch {
        kind: ListKind::Enumerated {
            enum_type,
            suffix: format,
        },
        start_value,
        prefix_bytes,
        prefix_cols,
        has_inline_content: prefix_bytes < line.len(),
    })
}

fn parse_list_marker(line: &str) -> Option<MarkerMatch> {
    parse_bullet_marker(line).or_else(|| parse_enum_marker(line, None))
}

fn parse_list_marker_with(line: &str, expected: Option<EnumType>) -> Option<MarkerMatch> {
    parse_bullet_marker(line).or_else(|| parse_enum_marker(line, expected))
}

fn compatible_kind(base: ListKind, next: ListKind) -> bool {
    match (base, next) {
        (ListKind::Bullet(a), ListKind::Bullet(b)) => a == b,
        (
            ListKind::Enumerated {
                enum_type: a_ty,
                suffix: a_fmt,
            },
            ListKind::Enumerated {
                enum_type: b_ty,
                suffix: b_fmt,
            },
        ) => a_fmt == b_fmt && (a_ty == b_ty || a_ty.is_none() || b_ty.is_none()),
        _ => false,
    }
}

struct BulletListHtmlRenderer;

impl NodeRenderer<BulletList> for BulletListHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        _: &BulletList,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "ul", node.attrs(), &[]);
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, "ul");
        context.cr(output);
    }
}

struct EnumeratedListHtmlRenderer;

impl NodeRenderer<EnumeratedList> for EnumeratedListHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        list: &EnumeratedList,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        let start_str;
        let mut extra: Vec<(&str, &str)> = Vec::new();
        if list.start != 1 {
            start_str = list.start.to_string();
            extra.push(("start", &start_str));
        }
        match list.enum_type {
            EnumType::Arabic => {}
            EnumType::LowerAlpha => extra.push(("type", "a")),
            EnumType::UpperAlpha => extra.push(("type", "A")),
            EnumType::LowerRoman => extra.push(("type", "i")),
            EnumType::UpperRoman => extra.push(("type", "I")),
        }
        write_open_tag(output, "ol", node.attrs(), &extra);
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, "ol");
        context.cr(output);
    }
}

struct ListItemHtmlRenderer;

impl NodeRenderer<ListItem> for ListItemHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        _: &ListItem,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "li", node.attrs(), &[]);
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, "li");
        context.cr(output);
    }
}

/// Block rule for `.rst` bullet and enumerated lists.
pub struct ListScanner;

impl BlockRule for ListScanner {
    const NAMES: &'static [&'static str] = &["rst_list"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        if state.line_indent(state.line()) != 0 {
            return None;
        }
        parse_list_marker(state.get_line(state.line())).map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let start = state.line();
        if state.line_indent(start) != 0 {
            return None;
        }
        let first_match = parse_list_marker(state.get_line(start))?;
        let base_kind = first_match.kind;

        let list_node = match base_kind {
            ListKind::Bullet(marker) => state.document.create_node(BulletList { marker }),
            ListKind::Enumerated { enum_type, .. } => state.document.create_node(EnumeratedList {
                start: first_match.start_value.unwrap_or(1),
                enum_type: enum_type.unwrap_or(EnumType::Arabic),
            }),
        };

        let mut cursor = start;
        let mut last_consumed_end = start;
        let mut current_match = Some(first_match);

        while let Some(item_match) = current_match.take() {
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

            // Compute effective item body indent: use the minimum indentation of
            // continuation lines if present, otherwise align after the marker.
            let cont_min_indent = (item_start + 1..item_end)
                .filter(|&line| !state.is_empty(line))
                .map(|line| state.line_indent(line).max(0) as usize)
                .min();
            let rel_body_indent = match cont_min_indent {
                Some(min_cont) if item_match.has_inline_content => {
                    min_cont.min(item_match.prefix_cols).max(1)
                }
                Some(min_cont) => min_cont.max(1),
                None => item_match.prefix_cols,
            };
            let body_indent = state.block_indent().saturating_add(rel_body_indent);

            let item_node = state.document.create_node(ListItem);
            let _ = state.tokenize_nested_range_with_prefix(
                item_node,
                item_start..item_end,
                body_indent,
                |line, _| (line == item_start).then_some(item_match.prefix_bytes),
            );
            state.document.push_child(list_node, item_node);

            last_consumed_end = item_end;

            // Skip blank lines between items and check if another compatible item starts.
            let mut next = item_end;
            while next < state.line_max() && state.is_empty(next) {
                next += 1;
            }
            let expected_enum = match base_kind {
                ListKind::Enumerated { enum_type, .. } => enum_type,
                ListKind::Bullet(_) => None,
            };
            if next < state.line_max()
                && state.line_indent(next) == 0
                && let Some(next_match) =
                    parse_list_marker_with(state.get_line(next), expected_enum)
                && compatible_kind(base_kind, next_match.kind)
            {
                cursor = next;
                current_match = Some(next_match);
            }
        }

        Some((Some(list_node), last_consumed_end - start))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<ListScanner>()
        .after::<ExplicitMarkupScanner>();
    md.add_renderer::<BulletList, _>("html", BulletListHtmlRenderer);
    md.add_renderer::<BulletList, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<EnumeratedList, _>("html", EnumeratedListHtmlRenderer);
    md.add_renderer::<EnumeratedList, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<ListItem, _>("html", ListItemHtmlRenderer);
    md.add_renderer::<ListItem, _>("text", PlainTextBlockRenderer);
}
