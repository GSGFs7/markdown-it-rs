//! Pure-Rust `Document -> PreviewSnapshot` IR converter with timing metrics.
//!
//! Consumes `markdown_it::Document` directly via public AST APIs without any
//! HTML renderer or WebView.

use std::collections::HashMap;
use std::ops::Range;
use std::time::Instant;

use markdown_it::MarkdownIt;
use markdown_it::common::utils::unescape_all;
use markdown_it::document::{Document, Node, NodeId, StructuralEvent, TextSpecial};
use markdown_it::plugin::{PairOptions, PluginSpec};
use markdown_it::plugins::cmark::block::blockquote::Blockquote;
use markdown_it::plugins::cmark::block::code::CodeBlock;
use markdown_it::plugins::cmark::block::fence::CodeFence;
use markdown_it::plugins::cmark::block::heading::ATXHeading;
use markdown_it::plugins::cmark::block::hr::ThematicBreak;
use markdown_it::plugins::cmark::block::lheading::SetextHeader;
use markdown_it::plugins::cmark::block::list::{BulletList, ListItem, OrderedList};
use markdown_it::plugins::cmark::block::paragraph::Paragraph;
use markdown_it::plugins::cmark::block::reference::Definition;
use markdown_it::plugins::cmark::inline::autolink::Autolink;
use markdown_it::plugins::cmark::inline::backticks::CodeInline;
use markdown_it::plugins::cmark::inline::emphasis::{Em, Strong};
use markdown_it::plugins::cmark::inline::image::Image;
use markdown_it::plugins::cmark::inline::link::Link;
use markdown_it::plugins::cmark::inline::newline::{Hardbreak, Softbreak};
use markdown_it::plugins::extra::footnote::{
    self,
    FootnoteBackref,
    FootnoteItem,
    FootnoteReference,
    FootnoteSection,
};
use markdown_it::plugins::extra::linkify::{self, Linkified};
use markdown_it::plugins::extra::mark::{self, Mark};
use markdown_it::plugins::extra::math::{self, MathBlock, MathInline};
use markdown_it::plugins::extra::strikethrough::{self, Strikethrough};
use markdown_it::plugins::extra::tables::{
    self,
    ColumnAlignment,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableRow,
};
use markdown_it::plugins::extra::tasklist::{self, TaskListMarker};
use markdown_it::plugins::html::html_block::HtmlBlock;
use markdown_it::plugins::html::html_inline::HtmlInline;

/// An intentionally unhandled custom AST-only plugin node to demonstrate
/// predictable unknown-node fallback in the GPUI preview.
#[derive(Debug)]
pub struct UnknownDemoWidget;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RunStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub mark: bool,
    pub code: bool,
    pub raw_html: bool,
    pub math: bool,
    pub footnote_ref: bool,
    pub unknown: bool,
    pub link: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleSpan {
    pub range: Range<usize>,
    pub style: RunStyle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    FootnoteItem(usize),
    FootnoteRef { number: usize, sub_id: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRange {
    pub range: Range<usize>,
    pub target: LinkTarget,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RichText {
    pub text: String,
    pub spans: Vec<StyleSpan>,
    pub links: Vec<LinkRange>,
}

impl RichText {
    fn push_styled(&mut self, slice: &str, style: &RunStyle, target: Option<&LinkTarget>) {
        if slice.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(slice);
        let end = self.text.len();
        if *style != RunStyle::default() {
            self.spans.push(StyleSpan {
                range: start..end,
                style: style.clone(),
            });
        }
        if let Some(target) = target {
            self.links.push(LinkRange {
                range: start..end,
                target: target.clone(),
            });
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineChunk {
    RichText(RichText),
    Checkbox {
        checked: bool,
    },
    Image {
        url: String,
        alt: String,
        title: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItemBlock {
    pub tight_inlines: Vec<InlineChunk>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootnoteEntry {
    pub number: usize,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        inlines: Vec<InlineChunk>,
    },
    Paragraph(Vec<InlineChunk>),
    List {
        ordered: bool,
        start: u32,
        items: Vec<ListItemBlock>,
    },
    Blockquote(Vec<Block>),
    ThematicBreak,
    CodeBlock {
        lang: Option<String>,
        code: String,
    },
    MathBlock(String),
    RawHtml(String),
    Table {
        alignments: Vec<ColumnAlignment>,
        head: Vec<Vec<Vec<InlineChunk>>>,
        body: Vec<Vec<Vec<InlineChunk>>>,
    },
    FootnoteSection(Vec<FootnoteEntry>),
    Unknown {
        type_name: &'static str,
        fallback_text: String,
    },
}

#[derive(Debug, Clone)]
pub struct PreviewSnapshot {
    pub revision: u64,
    pub block_count: usize,
    pub parse_us: u128,
    pub ir_us: u128,
    pub blocks: Vec<Block>,
    pub footnote_section_block: Option<usize>,
    pub footnote_ref_blocks: HashMap<(usize, usize), usize>,
}

pub fn build_parser() -> MarkdownIt {
    let unknown_pair = PairOptions::new("{{", "}}").allow_empty(false);
    let unknown_plugin = PluginSpec::new("unknown_demo_widget")
        .inline_leaf::<UnknownDemoWidget>()
        .marker('{')
        .parse(move |cx| {
            cx.consume_pair(&unknown_pair)?;
            Some(UnknownDemoWidget)
        })
        .ast_only()
        .finish();

    let mut md = MarkdownIt::empty();
    markdown_it::plugins::cmark::add(&mut md);
    markdown_it::plugins::html::add(&mut md);
    tables::add(&mut md);
    strikethrough::add(&mut md);
    mark::add(&mut md);
    tasklist::add(&mut md);
    footnote::add(&mut md);
    math::add(&mut md);
    linkify::add(&mut md);
    unknown_plugin.install(&mut md);
    md
}

pub fn parse_to_snapshot(md: &MarkdownIt, source: &str, revision: u64) -> PreviewSnapshot {
    let t0 = Instant::now();
    let doc = md.parse(source);
    let parse_us = t0.elapsed().as_micros();

    let t1 = Instant::now();
    let blocks = extract_document(&doc);
    let mut footnote_section_block = None;
    let mut footnote_ref_blocks = HashMap::new();
    for (idx, block) in blocks.iter().enumerate() {
        if matches!(block, Block::FootnoteSection(_)) {
            footnote_section_block = Some(idx);
        } else {
            collect_footnote_ref_blocks(block, idx, &mut footnote_ref_blocks);
        }
    }
    let ir_us = t1.elapsed().as_micros();

    let block_count = blocks.len();
    PreviewSnapshot {
        revision,
        block_count,
        parse_us,
        ir_us,
        blocks,
        footnote_section_block,
        footnote_ref_blocks,
    }
}

fn collect_footnote_ref_blocks(
    block: &Block,
    top_block_idx: usize,
    out: &mut HashMap<(usize, usize), usize>,
) {
    fn scan_chunks(
        chunks: &[InlineChunk],
        top_block_idx: usize,
        out: &mut HashMap<(usize, usize), usize>,
    ) {
        for chunk in chunks {
            if let InlineChunk::RichText(rt) = chunk {
                for link in &rt.links {
                    if let LinkTarget::FootnoteItem(number) = link.target {
                        // Record every occurrence's sub_id in order of appearance.
                        let mut sub_id = 1usize;
                        while out.contains_key(&(number, sub_id)) {
                            sub_id += 1;
                        }
                        out.insert((number, sub_id), top_block_idx);
                    }
                }
            }
        }
    }

    match block {
        Block::Heading { inlines, .. } | Block::Paragraph(inlines) => {
            scan_chunks(inlines, top_block_idx, out);
        }
        Block::List { items, .. } => {
            for item in items {
                scan_chunks(&item.tight_inlines, top_block_idx, out);
                for b in &item.blocks {
                    collect_footnote_ref_blocks(b, top_block_idx, out);
                }
            }
        }
        Block::Blockquote(children) => {
            for b in children {
                collect_footnote_ref_blocks(b, top_block_idx, out);
            }
        }
        Block::Table { head, body, .. } => {
            for row in head.iter().chain(body.iter()) {
                for cell in row {
                    scan_chunks(cell, top_block_idx, out);
                }
            }
        }
        _ => {}
    }
}

fn flush_rich_text(chunks: &mut Vec<InlineChunk>, current: &mut RichText) {
    if !current.is_empty() {
        chunks.push(InlineChunk::RichText(std::mem::take(current)));
    }
}

fn collect_image_alt(doc: &Document, image_id: NodeId) -> String {
    let mut out = String::new();
    for event in doc.events(image_id) {
        let node = event.node();
        if node.id() == image_id {
            continue;
        }
        if let StructuralEvent::Leaf(node) = event {
            if let Some(text) = doc.text(node.id()) {
                out.push_str(text);
            } else if let Some(special) = node.cast::<TextSpecial>() {
                out.push_str(special.content());
            } else if node.is::<Softbreak>() || node.is::<Hardbreak>() {
                out.push('\n');
            }
        }
    }
    out
}

fn extract_inlines(doc: &Document, container_id: NodeId) -> Vec<InlineChunk> {
    let mut chunks = Vec::new();
    let mut current = RichText::default();

    let mut style = RunStyle::default();
    let mut bold_depth = 0usize;
    let mut italic_depth = 0usize;
    let mut strike_depth = 0usize;
    let mut mark_depth = 0usize;
    let mut code_depth = 0usize;
    let mut link_stack: Vec<LinkTarget> = Vec::new();
    let mut skip_image_depth = 0usize;

    for event in doc.events(container_id) {
        let node = event.node();
        if node.id() == container_id {
            continue;
        }

        if skip_image_depth > 0 {
            match event {
                StructuralEvent::Enter(_) => skip_image_depth += 1,
                StructuralEvent::Exit(_) => skip_image_depth -= 1,
                StructuralEvent::Leaf(_) => {}
            }
            continue;
        }

        match event {
            StructuralEvent::Enter(node) => {
                if node.is::<Strong>() {
                    bold_depth += 1;
                    style.bold = true;
                } else if node.is::<Em>() {
                    italic_depth += 1;
                    style.italic = true;
                } else if node.is::<Strikethrough>() {
                    strike_depth += 1;
                    style.strike = true;
                } else if node.is::<Mark>() {
                    mark_depth += 1;
                    style.mark = true;
                } else if node.is::<CodeInline>() {
                    code_depth += 1;
                    style.code = true;
                } else if let Some(link) = node.cast::<Link>() {
                    link_stack.push(LinkTarget::Url(link.url.clone()));
                    style.link = true;
                } else if let Some(auto) = node.cast::<Autolink>() {
                    link_stack.push(LinkTarget::Url(auto.url.clone()));
                    style.link = true;
                } else if let Some(linkified) = node.cast::<Linkified>() {
                    link_stack.push(LinkTarget::Url(linkified.url.clone()));
                    style.link = true;
                } else if let Some(image) = node.cast::<Image>() {
                    flush_rich_text(&mut chunks, &mut current);
                    chunks.push(InlineChunk::Image {
                        url: image.url.clone(),
                        alt: collect_image_alt(doc, node.id()),
                        title: image.title.clone(),
                    });
                    skip_image_depth = 1;
                }
            }
            StructuralEvent::Exit(node) => {
                if node.is::<Strong>() {
                    bold_depth -= 1;
                    style.bold = bold_depth > 0;
                } else if node.is::<Em>() {
                    italic_depth -= 1;
                    style.italic = italic_depth > 0;
                } else if node.is::<Strikethrough>() {
                    strike_depth -= 1;
                    style.strike = strike_depth > 0;
                } else if node.is::<Mark>() {
                    mark_depth -= 1;
                    style.mark = mark_depth > 0;
                } else if node.is::<CodeInline>() {
                    code_depth -= 1;
                    style.code = code_depth > 0;
                } else if node.is::<Link>() || node.is::<Autolink>() || node.is::<Linkified>() {
                    link_stack.pop();
                    style.link = !link_stack.is_empty();
                }
            }
            StructuralEvent::Leaf(node) => {
                let active_link = link_stack.last();
                if let Some(text) = doc.text(node.id()) {
                    current.push_styled(text, &style, active_link);
                } else if let Some(special) = node.cast::<TextSpecial>() {
                    current.push_styled(special.content(), &style, active_link);
                } else if node.is::<Softbreak>() {
                    current.push_styled(" ", &style, active_link);
                } else if node.is::<Hardbreak>() {
                    current.push_styled("\n", &style, active_link);
                } else if let Some(marker) = node.cast::<TaskListMarker>() {
                    flush_rich_text(&mut chunks, &mut current);
                    chunks.push(InlineChunk::Checkbox {
                        checked: marker.checked,
                    });
                } else if let Some(html) = node.cast::<HtmlInline>() {
                    let mut html_style = style.clone();
                    html_style.raw_html = true;
                    current.push_styled(html.as_str(), &html_style, active_link);
                } else if let Some(math_inline) = node.cast::<MathInline>() {
                    let mut math_style = style.clone();
                    math_style.math = true;
                    current.push_styled(
                        &format!("${}$", math_inline.as_str()),
                        &math_style,
                        active_link,
                    );
                } else if let Some(fn_ref) = node.cast::<FootnoteReference>() {
                    let mut ref_style = style.clone();
                    ref_style.footnote_ref = true;
                    let target = LinkTarget::FootnoteItem(fn_ref.number);
                    current.push_styled(&format!("[{}]", fn_ref.number), &ref_style, Some(&target));
                } else if let Some(backref) = node.cast::<FootnoteBackref>() {
                    let mut ref_style = style.clone();
                    ref_style.footnote_ref = true;
                    let target = LinkTarget::FootnoteRef {
                        number: backref.number,
                        sub_id: backref.sub_id,
                    };
                    current.push_styled(
                        &format!(" ↩{}", backref.number),
                        &ref_style,
                        Some(&target),
                    );
                } else if let Some(link) = node.cast::<Link>() {
                    let mut link_style = style.clone();
                    link_style.link = true;
                    let target = LinkTarget::Url(link.url.clone());
                    let label = if link.url.is_empty() {
                        "(empty link)"
                    } else {
                        link.url.as_str()
                    };
                    current.push_styled(label, &link_style, Some(&target));
                } else if let Some(image) = node.cast::<Image>() {
                    flush_rich_text(&mut chunks, &mut current);
                    chunks.push(InlineChunk::Image {
                        url: image.url.clone(),
                        alt: String::new(),
                        title: image.title.clone(),
                    });
                } else {
                    let mut unk_style = style.clone();
                    unk_style.unknown = true;
                    let short = node.name().rsplit("::").next().unwrap_or(node.name());
                    current.push_styled(&format!("[unknown:{short}]"), &unk_style, active_link);
                }
            }
        }
    }

    flush_rich_text(&mut chunks, &mut current);
    merge_adjacent_rich_text(chunks)
}

fn is_known_block(node: &Node) -> bool {
    node.is::<ATXHeading>()
        || node.is::<SetextHeader>()
        || node.is::<Paragraph>()
        || node.is::<BulletList>()
        || node.is::<OrderedList>()
        || node.is::<Blockquote>()
        || node.is::<ThematicBreak>()
        || node.is::<CodeBlock>()
        || node.is::<CodeFence>()
        || node.is::<MathBlock>()
        || node.is::<HtmlBlock>()
        || node.is::<Table>()
        || node.is::<FootnoteSection>()
        || node.is::<Definition>()
}

fn extract_list_items(doc: &Document, list_id: NodeId) -> Vec<ListItemBlock> {
    let mut items = Vec::new();
    for &item_id in doc.node(list_id).children() {
        let item = doc.node(item_id);
        if !item.is::<ListItem>() {
            continue;
        }
        let mut tight_inlines = Vec::new();
        let mut blocks = Vec::new();
        let mut inline_children = Vec::new();

        for &child_id in item.children() {
            let child = doc.node(child_id);
            if is_known_block(child) {
                if !inline_children.is_empty() {
                    tight_inlines.extend(extract_inline_nodes(doc, &inline_children));
                    inline_children.clear();
                }
                if let Some(block) = extract_block(doc, child_id) {
                    blocks.push(block);
                }
            } else {
                inline_children.push(child_id);
            }
        }
        if !inline_children.is_empty() {
            tight_inlines.extend(extract_inline_nodes(doc, &inline_children));
        }

        items.push(ListItemBlock {
            tight_inlines,
            blocks,
        });
    }
    items
}

fn extract_inline_nodes(doc: &Document, node_ids: &[NodeId]) -> Vec<InlineChunk> {
    let mut chunks = Vec::new();
    let mut current = RichText::default();

    for &node_id in node_ids {
        let node = doc.node(node_id);
        if node.children().is_empty() {
            if let Some(text) = doc.text(node_id) {
                current.push_styled(text, &RunStyle::default(), None);
            } else if let Some(special) = node.cast::<TextSpecial>() {
                current.push_styled(special.content(), &RunStyle::default(), None);
            } else if let Some(marker) = node.cast::<TaskListMarker>() {
                flush_rich_text(&mut chunks, &mut current);
                chunks.push(InlineChunk::Checkbox {
                    checked: marker.checked,
                });
            } else if node.is::<Softbreak>() {
                current.push_styled(" ", &RunStyle::default(), None);
            } else if node.is::<Hardbreak>() {
                current.push_styled("\n", &RunStyle::default(), None);
            } else if let Some(html) = node.cast::<HtmlInline>() {
                let mut s = RunStyle::default();
                s.raw_html = true;
                current.push_styled(html.as_str(), &s, None);
            } else if let Some(math_inline) = node.cast::<MathInline>() {
                let mut s = RunStyle::default();
                s.math = true;
                current.push_styled(&format!("${}$", math_inline.as_str()), &s, None);
            } else if let Some(fn_ref) = node.cast::<FootnoteReference>() {
                let mut s = RunStyle::default();
                s.footnote_ref = true;
                let target = LinkTarget::FootnoteItem(fn_ref.number);
                current.push_styled(&format!("[{}]", fn_ref.number), &s, Some(&target));
            } else if let Some(image) = node.cast::<Image>() {
                flush_rich_text(&mut chunks, &mut current);
                chunks.push(InlineChunk::Image {
                    url: image.url.clone(),
                    alt: String::new(),
                    title: image.title.clone(),
                });
            } else {
                let mut s = RunStyle::default();
                s.unknown = true;
                let short = node.name().rsplit("::").next().unwrap_or(node.name());
                current.push_styled(&format!("[unknown:{short}]"), &s, None);
            }
        } else {
            // Inline container directly under tight ListItem (e.g. `- **bold**`)
            flush_rich_text(&mut chunks, &mut current);
            if let Some(image) = node.cast::<Image>() {
                chunks.push(InlineChunk::Image {
                    url: image.url.clone(),
                    alt: collect_image_alt(doc, node_id),
                    title: image.title.clone(),
                });
                continue;
            }
            let mut inner = extract_inlines(doc, node_id);
            let outer_link = node
                .cast::<Link>()
                .map(|l| LinkTarget::Url(l.url.clone()))
                .or_else(|| {
                    node.cast::<Autolink>()
                        .map(|a| LinkTarget::Url(a.url.clone()))
                })
                .or_else(|| {
                    node.cast::<Linkified>()
                        .map(|l| LinkTarget::Url(l.url.clone()))
                });
            for chunk in &mut inner {
                if let InlineChunk::RichText(rt) = chunk {
                    let full_range = 0..rt.text.len();
                    let mut extra = RunStyle::default();
                    extra.bold = node.is::<Strong>();
                    extra.italic = node.is::<Em>();
                    extra.strike = node.is::<Strikethrough>();
                    extra.mark = node.is::<Mark>();
                    extra.code = node.is::<CodeInline>();
                    extra.link = outer_link.is_some();
                    if extra != RunStyle::default() && !rt.text.is_empty() {
                        rt.spans.insert(
                            0,
                            StyleSpan {
                                range: full_range.clone(),
                                style: extra,
                            },
                        );
                    }
                    if let Some(target) = &outer_link
                        && !rt.text.is_empty()
                    {
                        rt.links.push(LinkRange {
                            range: full_range,
                            target: target.clone(),
                        });
                    }
                }
            }
            chunks.extend(inner);
        }
    }

    flush_rich_text(&mut chunks, &mut current);
    merge_adjacent_rich_text(chunks)
}

fn merge_adjacent_rich_text(chunks: Vec<InlineChunk>) -> Vec<InlineChunk> {
    let mut merged: Vec<InlineChunk> = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        match (merged.last_mut(), chunk) {
            (Some(InlineChunk::RichText(prev)), InlineChunk::RichText(next)) => {
                let offset = prev.text.len();
                prev.text.push_str(&next.text);
                for mut span in next.spans {
                    span.range.start += offset;
                    span.range.end += offset;
                    prev.spans.push(span);
                }
                for mut link in next.links {
                    link.range.start += offset;
                    link.range.end += offset;
                    prev.links.push(link);
                }
            }
            (_, other) => merged.push(other),
        }
    }
    merged
}

fn extract_table_section(doc: &Document, section_id: NodeId) -> Vec<Vec<Vec<InlineChunk>>> {
    let mut rows = Vec::new();
    for &row_id in doc.node(section_id).children() {
        let row = doc.node(row_id);
        if !row.is::<TableRow>() {
            continue;
        }
        let mut cells = Vec::new();
        for &cell_id in row.children() {
            if doc.node(cell_id).is::<TableCell>() {
                cells.push(extract_inlines(doc, cell_id));
            }
        }
        rows.push(cells);
    }
    rows
}

fn collect_fallback_text(doc: &Document, root_id: NodeId) -> String {
    let mut out = String::new();
    for event in doc.events(root_id) {
        if let StructuralEvent::Leaf(node) = event {
            if let Some(text) = doc.text(node.id()) {
                out.push_str(text);
            } else if let Some(special) = node.cast::<TextSpecial>() {
                out.push_str(special.content());
            }
        }
    }
    out
}

fn extract_block(doc: &Document, node_id: NodeId) -> Option<Block> {
    let node = doc.node(node_id);
    if node.is::<Definition>() {
        return None;
    }
    if let Some(h) = node.cast::<ATXHeading>() {
        return Some(Block::Heading {
            level: h.level,
            inlines: extract_inlines(doc, node_id),
        });
    }
    if let Some(h) = node.cast::<SetextHeader>() {
        return Some(Block::Heading {
            level: h.level,
            inlines: extract_inlines(doc, node_id),
        });
    }
    if node.is::<Paragraph>() {
        return Some(Block::Paragraph(extract_inlines(doc, node_id)));
    }
    if node.is::<BulletList>() {
        return Some(Block::List {
            ordered: false,
            start: 1,
            items: extract_list_items(doc, node_id),
        });
    }
    if let Some(list) = node.cast::<OrderedList>() {
        return Some(Block::List {
            ordered: true,
            start: list.start,
            items: extract_list_items(doc, node_id),
        });
    }
    if node.is::<Blockquote>() {
        let children = node
            .children()
            .iter()
            .filter_map(|&child| extract_block(doc, child))
            .collect();
        return Some(Block::Blockquote(children));
    }
    if node.is::<ThematicBreak>() {
        return Some(Block::ThematicBreak);
    }
    if let Some(code) = node.cast::<CodeBlock>() {
        return Some(Block::CodeBlock {
            lang: None,
            code: code.as_str().to_owned(),
        });
    }
    if let Some(fence) = node.cast::<CodeFence>() {
        let unescaped = unescape_all(&fence.info);
        let lang = unescaped
            .split_whitespace()
            .next()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        return Some(Block::CodeBlock {
            lang,
            code: fence.as_str().to_owned(),
        });
    }
    if let Some(math_block) = node.cast::<MathBlock>() {
        return Some(Block::MathBlock(math_block.as_str().to_owned()));
    }
    if let Some(html) = node.cast::<HtmlBlock>() {
        return Some(Block::RawHtml(html.as_str().to_owned()));
    }
    if let Some(table) = node.cast::<Table>() {
        let mut head = Vec::new();
        let mut body = Vec::new();
        for &sec_id in node.children() {
            let sec = doc.node(sec_id);
            if sec.is::<TableHead>() {
                head = extract_table_section(doc, sec_id);
            } else if sec.is::<TableBody>() {
                body = extract_table_section(doc, sec_id);
            }
        }
        return Some(Block::Table {
            alignments: table.alignments.clone(),
            head,
            body,
        });
    }
    if node.is::<FootnoteSection>() {
        let mut entries = Vec::new();
        for &item_id in node.children() {
            let item = doc.node(item_id);
            if let Some(fn_item) = item.cast::<FootnoteItem>() {
                let blocks = item
                    .children()
                    .iter()
                    .filter_map(|&child| extract_block(doc, child))
                    .collect();
                entries.push(FootnoteEntry {
                    number: fn_item.number,
                    blocks,
                });
            }
        }
        return Some(Block::FootnoteSection(entries));
    }

    Some(Block::Unknown {
        type_name: node.name(),
        fallback_text: collect_fallback_text(doc, node_id),
    })
}

pub fn extract_document(doc: &Document) -> Vec<Block> {
    doc.node(doc.root())
        .children()
        .iter()
        .filter_map(|&child| extract_block(doc, child))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_extracts_all_expected_block_kinds() {
        let sample = r##"# Heading

Paragraph with footnote[^1].

- item

3. ordered

> quote

| A | B |
| - | - |
| 1 | 2 |

```rust
let x = 1;
```

$$
x^2
$$

<div>html</div>

[^1]: note
"##;
        let md = build_parser();
        let snap = parse_to_snapshot(&md, sample, 1);
        assert_eq!(snap.revision, 1);
        assert!(
            snap.blocks
                .iter()
                .any(|b| matches!(b, Block::Heading { level: 1, .. }))
        );
        assert!(
            snap.blocks
                .iter()
                .any(|b| matches!(b, Block::List { ordered: false, .. }))
        );
        assert!(snap.blocks.iter().any(|b| matches!(
            b,
            Block::List {
                ordered: true,
                start: 3,
                ..
            }
        )));
        assert!(
            snap.blocks
                .iter()
                .any(|b| matches!(b, Block::Blockquote(_)))
        );
        assert!(snap.blocks.iter().any(|b| matches!(b, Block::Table { .. })));
        assert!(
            snap.blocks
                .iter()
                .any(|b| matches!(b, Block::CodeBlock { lang: Some(_), .. }))
        );
        assert!(snap.blocks.iter().any(|b| matches!(b, Block::MathBlock(_))));
        assert!(snap.blocks.iter().any(|b| matches!(b, Block::RawHtml(_))));
        assert!(
            snap.blocks
                .iter()
                .any(|b| matches!(b, Block::FootnoteSection(_)))
        );
    }
}
