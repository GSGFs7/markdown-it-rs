//! Stage-1 acceptance tests for native (non-HTML) AST consumption.
//!
//! These tests intentionally use only the public `markdown_it` API without
//! invoking any HTML or text renderer. They verify that a native application
//! (such as a GPUI Markdown reader/editor) can extract structured blocks,
//! styled inline runs, plugin semantics, and (when enabled) source maps
//! directly from `Document`.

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
use markdown_it::plugins::extra::math::{self, MathBlock, MathInline};
use markdown_it::plugins::extra::tables::{
    ColumnAlignment,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableRow,
};
use markdown_it::plugins::extra::tasklist::TaskListMarker;
use markdown_it::plugins::extra::{mark, strikethrough, tables, tasklist};
use markdown_it::plugins::html::html_block::HtmlBlock;
use markdown_it::plugins::html::html_inline::HtmlInline;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct InlineStyle {
    strong: bool,
    em: bool,
    strike: bool,
    mark: bool,
    code: bool,
    link: Option<(String, Option<String>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum InlineItem {
    Text {
        text: String,
        style: InlineStyle,
    },
    Softbreak,
    Hardbreak,
    Image {
        url: String,
        title: Option<String>,
        alt: String,
    },
    RawHtml(String),
    TaskCheckbox {
        checked: bool,
    },
    FootnoteRef {
        number: usize,
        sub_id: usize,
    },
    FootnoteBackref {
        number: usize,
        sub_id: usize,
    },
    MathInline(String),
    EmptyLink {
        url: String,
        title: Option<String>,
    },
    CustomBadge(String),
    UnknownLeaf(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NativeBlock {
    Heading {
        level: u8,
        inlines: Vec<InlineItem>,
    },
    Paragraph(Vec<InlineItem>),
    BulletList {
        marker: char,
        items: Vec<NativeListItem>,
    },
    OrderedList {
        start: u32,
        marker: char,
        items: Vec<NativeListItem>,
    },
    Blockquote(Vec<NativeBlock>),
    ThematicBreak,
    CodeBlock {
        lang: Option<String>,
        code: String,
    },
    MathBlock(String),
    RawHtml(String),
    Table {
        alignments: Vec<ColumnAlignment>,
        head: Vec<Vec<Vec<InlineItem>>>,
        body: Vec<Vec<Vec<InlineItem>>>,
    },
    FootnoteSection(Vec<NativeFootnoteItem>),
    UnknownBlock {
        type_name: &'static str,
        fallback_text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NativeFootnoteItem {
    number: usize,
    blocks: Vec<NativeBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NativeListItem {
    tight_inlines: Vec<InlineItem>,
    blocks: Vec<NativeBlock>,
}

#[derive(Debug)]
struct CustomBadge {
    label: String,
}

#[derive(Debug)]
struct OpaquePluginNode;

fn collect_image_alt(doc: &Document, image_id: NodeId) -> String {
    let mut out = String::new();
    for event in doc.events(image_id) {
        let node = event.node();
        if node.id() == image_id {
            continue;
        }
        match event {
            StructuralEvent::Leaf(node) => {
                if let Some(text) = doc.text(node.id()) {
                    out.push_str(text);
                } else if let Some(special) = node.cast::<TextSpecial>() {
                    out.push_str(special.content());
                } else if node.is::<Softbreak>() || node.is::<Hardbreak>() {
                    out.push('\n');
                }
            }
            StructuralEvent::Enter(_) | StructuralEvent::Exit(_) => {}
        }
    }
    out
}

fn extract_inlines(doc: &Document, container_id: NodeId) -> Vec<InlineItem> {
    let mut items = Vec::new();
    let mut style = InlineStyle::default();
    let mut strong_depth = 0usize;
    let mut em_depth = 0usize;
    let mut strike_depth = 0usize;
    let mut mark_depth = 0usize;
    let mut code_depth = 0usize;
    let mut link_stack: Vec<(String, Option<String>)> = Vec::new();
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
                    strong_depth += 1;
                    style.strong = true;
                } else if node.is::<Em>() {
                    em_depth += 1;
                    style.em = true;
                } else if node.is::<strikethrough::Strikethrough>() {
                    strike_depth += 1;
                    style.strike = true;
                } else if node.is::<mark::Mark>() {
                    mark_depth += 1;
                    style.mark = true;
                } else if node.is::<CodeInline>() {
                    code_depth += 1;
                    style.code = true;
                } else if let Some(link) = node.cast::<Link>() {
                    let target = (link.url.clone(), link.title.clone());
                    link_stack.push(target.clone());
                    style.link = Some(target);
                } else if let Some(auto) = node.cast::<Autolink>() {
                    let target = (auto.url.clone(), None);
                    link_stack.push(target.clone());
                    style.link = Some(target);
                } else if let Some(image) = node.cast::<Image>() {
                    items.push(InlineItem::Image {
                        url: image.url.clone(),
                        title: image.title.clone(),
                        alt: collect_image_alt(doc, node.id()),
                    });
                    skip_image_depth = 1;
                }
            }
            StructuralEvent::Exit(node) => {
                if node.is::<Strong>() {
                    strong_depth -= 1;
                    style.strong = strong_depth > 0;
                } else if node.is::<Em>() {
                    em_depth -= 1;
                    style.em = em_depth > 0;
                } else if node.is::<strikethrough::Strikethrough>() {
                    strike_depth -= 1;
                    style.strike = strike_depth > 0;
                } else if node.is::<mark::Mark>() {
                    mark_depth -= 1;
                    style.mark = mark_depth > 0;
                } else if node.is::<CodeInline>() {
                    code_depth -= 1;
                    style.code = code_depth > 0;
                } else if node.is::<Link>() || node.is::<Autolink>() {
                    link_stack.pop();
                    style.link = link_stack.last().cloned();
                }
            }
            StructuralEvent::Leaf(node) => {
                if let Some(text) = doc.text(node.id()) {
                    items.push(InlineItem::Text {
                        text: text.to_owned(),
                        style: style.clone(),
                    });
                } else if let Some(special) = node.cast::<TextSpecial>() {
                    items.push(InlineItem::Text {
                        text: special.content().to_owned(),
                        style: style.clone(),
                    });
                } else if node.is::<Softbreak>() {
                    items.push(InlineItem::Softbreak);
                } else if node.is::<Hardbreak>() {
                    items.push(InlineItem::Hardbreak);
                } else if let Some(html) = node.cast::<HtmlInline>() {
                    items.push(InlineItem::RawHtml(html.as_str().to_owned()));
                } else if let Some(marker) = node.cast::<TaskListMarker>() {
                    items.push(InlineItem::TaskCheckbox {
                        checked: marker.checked,
                    });
                } else if let Some(fn_ref) = node.cast::<FootnoteReference>() {
                    items.push(InlineItem::FootnoteRef {
                        number: fn_ref.number,
                        sub_id: fn_ref.sub_id,
                    });
                } else if let Some(backref) = node.cast::<FootnoteBackref>() {
                    items.push(InlineItem::FootnoteBackref {
                        number: backref.number,
                        sub_id: backref.sub_id,
                    });
                } else if let Some(math_inline) = node.cast::<MathInline>() {
                    items.push(InlineItem::MathInline(math_inline.as_str().to_owned()));
                } else if let Some(link) = node.cast::<Link>() {
                    // Empty container emits `Leaf`, not `Enter`/`Exit`.
                    items.push(InlineItem::EmptyLink {
                        url: link.url.clone(),
                        title: link.title.clone(),
                    });
                } else if let Some(image) = node.cast::<Image>() {
                    items.push(InlineItem::Image {
                        url: image.url.clone(),
                        title: image.title.clone(),
                        alt: String::new(),
                    });
                } else if let Some(badge) = node.cast::<CustomBadge>() {
                    items.push(InlineItem::CustomBadge(badge.label.clone()));
                } else {
                    items.push(InlineItem::UnknownLeaf(node.name()));
                }
            }
        }
    }

    items
}

fn extract_table_section(doc: &Document, section_id: NodeId) -> Vec<Vec<Vec<InlineItem>>> {
    let mut rows = Vec::new();
    for &row_id in doc.node(section_id).children() {
        let row = doc.node(row_id);
        if !row.is::<TableRow>() {
            continue;
        }
        let mut cells = Vec::new();
        for &cell_id in row.children() {
            let cell = doc.node(cell_id);
            if cell.is::<TableCell>() {
                cells.push(extract_inlines(doc, cell_id));
            }
        }
        rows.push(cells);
    }
    rows
}

fn extract_list_items(doc: &Document, list_id: NodeId) -> Vec<NativeListItem> {
    let mut items = Vec::new();
    for &item_id in doc.node(list_id).children() {
        let item = doc.node(item_id);
        if !item.is::<ListItem>() {
            continue;
        }
        let mut tight_inlines = Vec::new();
        let mut blocks = Vec::new();
        for &child_id in item.children() {
            let child = doc.node(child_id);
            if is_known_block(child) {
                if let Some(block) = extract_block(doc, child_id) {
                    blocks.push(block);
                }
            } else {
                // Tight list items flatten their Paragraph into direct inline children.
                tight_inlines.extend(extract_single_inline(doc, child_id));
            }
        }
        items.push(NativeListItem {
            tight_inlines,
            blocks,
        });
    }
    items
}

fn extract_single_inline(doc: &Document, node_id: NodeId) -> Vec<InlineItem> {
    let node = doc.node(node_id);
    if node.children().is_empty() {
        let mut items = Vec::new();
        if let Some(text) = doc.text(node_id) {
            items.push(InlineItem::Text {
                text: text.to_owned(),
                style: InlineStyle::default(),
            });
        } else if let Some(special) = node.cast::<TextSpecial>() {
            items.push(InlineItem::Text {
                text: special.content().to_owned(),
                style: InlineStyle::default(),
            });
        } else if let Some(marker) = node.cast::<TaskListMarker>() {
            items.push(InlineItem::TaskCheckbox {
                checked: marker.checked,
            });
        } else if node.is::<Softbreak>() {
            items.push(InlineItem::Softbreak);
        } else if node.is::<Hardbreak>() {
            items.push(InlineItem::Hardbreak);
        } else if let Some(html) = node.cast::<HtmlInline>() {
            items.push(InlineItem::RawHtml(html.as_str().to_owned()));
        } else if let Some(link) = node.cast::<Link>() {
            items.push(InlineItem::EmptyLink {
                url: link.url.clone(),
                title: link.title.clone(),
            });
        } else if let Some(image) = node.cast::<Image>() {
            items.push(InlineItem::Image {
                url: image.url.clone(),
                title: image.title.clone(),
                alt: String::new(),
            });
        } else {
            items.push(InlineItem::UnknownLeaf(node.name()));
        }
        return items;
    }

    // Inline container directly under tight ListItem (e.g. `- **bold**`)
    let mut style = InlineStyle::default();
    if node.is::<Strong>() {
        style.strong = true;
    } else if node.is::<Em>() {
        style.em = true;
    } else if node.is::<CodeInline>() {
        style.code = true;
    } else if let Some(link) = node.cast::<Link>() {
        style.link = Some((link.url.clone(), link.title.clone()));
    } else if let Some(image) = node.cast::<Image>() {
        return vec![InlineItem::Image {
            url: image.url.clone(),
            title: image.title.clone(),
            alt: collect_image_alt(doc, node_id),
        }];
    }

    let mut nested = extract_inlines(doc, node_id);
    for item in &mut nested {
        if let InlineItem::Text {
            style: item_style, ..
        } = item
        {
            item_style.strong |= style.strong;
            item_style.em |= style.em;
            item_style.code |= style.code;
            if item_style.link.is_none() {
                item_style.link = style.link.clone();
            }
        }
    }
    nested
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
        || node.is::<HtmlBlock>()
        || node.is::<Table>()
        || node.is::<Definition>()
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

fn extract_block(doc: &Document, node_id: NodeId) -> Option<NativeBlock> {
    let node = doc.node(node_id);
    if node.is::<Definition>() {
        return None;
    }
    if let Some(h) = node.cast::<ATXHeading>() {
        return Some(NativeBlock::Heading {
            level: h.level,
            inlines: extract_inlines(doc, node_id),
        });
    }
    if let Some(h) = node.cast::<SetextHeader>() {
        return Some(NativeBlock::Heading {
            level: h.level,
            inlines: extract_inlines(doc, node_id),
        });
    }
    if node.is::<Paragraph>() {
        return Some(NativeBlock::Paragraph(extract_inlines(doc, node_id)));
    }
    if let Some(list) = node.cast::<BulletList>() {
        return Some(NativeBlock::BulletList {
            marker: list.marker,
            items: extract_list_items(doc, node_id),
        });
    }
    if let Some(list) = node.cast::<OrderedList>() {
        return Some(NativeBlock::OrderedList {
            start: list.start,
            marker: list.marker,
            items: extract_list_items(doc, node_id),
        });
    }
    if node.is::<Blockquote>() {
        let children = node
            .children()
            .iter()
            .filter_map(|&child| extract_block(doc, child))
            .collect();
        return Some(NativeBlock::Blockquote(children));
    }
    if node.is::<ThematicBreak>() {
        return Some(NativeBlock::ThematicBreak);
    }
    if let Some(code) = node.cast::<CodeBlock>() {
        return Some(NativeBlock::CodeBlock {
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
        return Some(NativeBlock::CodeBlock {
            lang,
            code: fence.as_str().to_owned(),
        });
    }
    if let Some(math_block) = node.cast::<MathBlock>() {
        return Some(NativeBlock::MathBlock(math_block.as_str().to_owned()));
    }
    if let Some(html) = node.cast::<HtmlBlock>() {
        return Some(NativeBlock::RawHtml(html.as_str().to_owned()));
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
        return Some(NativeBlock::Table {
            alignments: table.alignments.clone(),
            head,
            body,
        });
    }
    if node.is::<FootnoteSection>() {
        let mut items = Vec::new();
        for &item_id in node.children() {
            let item = doc.node(item_id);
            if let Some(fn_item) = item.cast::<FootnoteItem>() {
                let blocks = item
                    .children()
                    .iter()
                    .filter_map(|&child| extract_block(doc, child))
                    .collect();
                items.push(NativeFootnoteItem {
                    number: fn_item.number,
                    blocks,
                });
            }
        }
        return Some(NativeBlock::FootnoteSection(items));
    }

    Some(NativeBlock::UnknownBlock {
        type_name: node.name(),
        fallback_text: collect_fallback_text(doc, node_id),
    })
}

fn extract_document(doc: &Document) -> Vec<NativeBlock> {
    doc.node(doc.root())
        .children()
        .iter()
        .filter_map(|&child| extract_block(doc, child))
        .collect()
}

fn parser_with_cmark_and_extras() -> MarkdownIt {
    let mut md = MarkdownIt::empty();
    markdown_it::plugins::cmark::add(&mut md);
    markdown_it::plugins::html::add(&mut md);
    tables::add(&mut md);
    strikethrough::add(&mut md);
    mark::add(&mut md);
    tasklist::add(&mut md);
    footnote::add(&mut md);
    math::add(&mut md);
    md
}

#[test]
fn baseline_plan_sample_default_and_sourcemap() {
    let mut md = MarkdownIt::new();
    tasklist::add(&mut md);

    let input = "# 标题\n\n[**打开**文档](/doc)\n\n- [x] 完成\n";
    let doc = md.parse(input);
    let blocks = extract_document(&doc);

    assert_eq!(blocks.len(), 3);
    assert_eq!(
        blocks[0],
        NativeBlock::Heading {
            level: 1,
            inlines: vec![InlineItem::Text {
                text: "标题".to_owned(),
                style: InlineStyle::default(),
            }],
        }
    );
    assert_eq!(
        blocks[1],
        NativeBlock::Paragraph(vec![
            InlineItem::Text {
                text: "打开".to_owned(),
                style: InlineStyle {
                    strong: true,
                    link: Some(("/doc".to_owned(), None)),
                    ..InlineStyle::default()
                },
            },
            InlineItem::Text {
                text: "文档".to_owned(),
                style: InlineStyle {
                    link: Some(("/doc".to_owned(), None)),
                    ..InlineStyle::default()
                },
            },
        ])
    );
    assert_eq!(
        blocks[2],
        NativeBlock::BulletList {
            marker: '-',
            items: vec![NativeListItem {
                tight_inlines: vec![
                    InlineItem::TaskCheckbox { checked: true },
                    InlineItem::Text {
                        text: "完成".to_owned(),
                        style: InlineStyle::default(),
                    },
                ],
                blocks: vec![],
            }],
        }
    );

    #[cfg(feature = "sourcemap")]
    {
        let mut saw_checkbox = false;
        let mut saw_done_text = false;
        for event in doc.events(doc.root()) {
            if let StructuralEvent::Leaf(node) = event {
                if let Some(marker) = node.cast::<TaskListMarker>() {
                    assert!(marker.checked);
                    // Documented behavior: generated TaskListMarker has no sourcemap.
                    assert!(node.srcmap().is_none());
                    saw_checkbox = true;
                } else if doc.text(node.id()) == Some("完成") {
                    let (start, end) = node
                        .srcmap()
                        .expect("text node should retain sourcemap")
                        .get_byte_offsets();
                    // Documented behavior: text retains original `[x] 完成` range.
                    assert_eq!(&input[start..end], "[x] 完成");
                    saw_done_text = true;
                }
            }
        }
        assert!(saw_checkbox && saw_done_text);
    }
}

#[test]
fn commonmark_blocks_and_empty_containers() {
    let md = parser_with_cmark_and_extras();
    let input = concat!(
        "# ATX 1\n\n",
        "###\n\n",
        "Setext 2\n---\n\n",
        "A paragraph.\n\n",
        "> quoted\n\n",
        "---\n\n",
        "    indented()\n\n",
        "```rust,no_run\nfn main() {}\n```\n\n",
        "<div>raw</div>\n\n",
        "[ref]: /target \"t\"\n",
    );

    let doc = md.parse(input);
    let blocks = extract_document(&doc);

    assert_eq!(
        blocks,
        vec![
            NativeBlock::Heading {
                level: 1,
                inlines: vec![InlineItem::Text {
                    text: "ATX 1".to_owned(),
                    style: InlineStyle::default(),
                }],
            },
            NativeBlock::Heading {
                level: 3,
                inlines: vec![],
            },
            NativeBlock::Heading {
                level: 2,
                inlines: vec![InlineItem::Text {
                    text: "Setext 2".to_owned(),
                    style: InlineStyle::default(),
                }],
            },
            NativeBlock::Paragraph(vec![InlineItem::Text {
                text: "A paragraph.".to_owned(),
                style: InlineStyle::default(),
            }]),
            NativeBlock::Blockquote(vec![NativeBlock::Paragraph(vec![InlineItem::Text {
                text: "quoted".to_owned(),
                style: InlineStyle::default(),
            }])]),
            NativeBlock::ThematicBreak,
            NativeBlock::CodeBlock {
                lang: None,
                code: "indented()\n".to_owned(),
            },
            NativeBlock::CodeBlock {
                lang: Some("rust,no_run".to_owned()),
                code: "fn main() {}\n".to_owned(),
            },
            NativeBlock::RawHtml("<div>raw</div>\n".to_owned()),
        ]
    );
}

#[test]
fn lists_start_number_tight_vs_loose_and_empty_item() {
    let md = parser_with_cmark_and_extras();
    let input = concat!(
        "3. tight one\n",
        "4. tight two\n\n",
        "- loose one\n\n",
        "- loose two\n\n",
        "-\n",
    );

    let doc = md.parse(input);
    let blocks = extract_document(&doc);

    assert_eq!(blocks.len(), 2);
    assert_eq!(
        blocks[0],
        NativeBlock::OrderedList {
            start: 3,
            marker: '.',
            items: vec![
                NativeListItem {
                    tight_inlines: vec![InlineItem::Text {
                        text: "tight one".to_owned(),
                        style: InlineStyle::default(),
                    }],
                    blocks: vec![],
                },
                NativeListItem {
                    tight_inlines: vec![InlineItem::Text {
                        text: "tight two".to_owned(),
                        style: InlineStyle::default(),
                    }],
                    blocks: vec![],
                },
            ],
        }
    );

    // Loose bullet list keeps Paragraph wrappers around item content; empty item has neither.
    assert_eq!(
        blocks[1],
        NativeBlock::BulletList {
            marker: '-',
            items: vec![
                NativeListItem {
                    tight_inlines: vec![],
                    blocks: vec![NativeBlock::Paragraph(vec![InlineItem::Text {
                        text: "loose one".to_owned(),
                        style: InlineStyle::default(),
                    }])],
                },
                NativeListItem {
                    tight_inlines: vec![],
                    blocks: vec![NativeBlock::Paragraph(vec![InlineItem::Text {
                        text: "loose two".to_owned(),
                        style: InlineStyle::default(),
                    }])],
                },
                NativeListItem {
                    tight_inlines: vec![],
                    blocks: vec![],
                },
            ],
        }
    );
}

#[test]
fn inline_semantics_nested_style_recovery_breaks_images_and_html() {
    let md = parser_with_cmark_and_extras();
    let input = concat!(
        "plain \\*esc\\* &amp; `code` ",
        "[**bold *both*** plain](/url \"ttl\") after\n",
        "soft  \n",
        "hard ![alt *em* `c`](/img.png \"it\") ",
        "[](/empty) <https://example.org> <span>hi</span>\n",
    );

    let doc = md.parse(input);
    let blocks = extract_document(&doc);

    let NativeBlock::Paragraph(inlines) = &blocks[0] else {
        panic!("expected paragraph, got {blocks:?}");
    };

    // Nested style recovery: "after" must have clean default style after exiting Link/Strong/Em.
    let after = inlines
        .iter()
        .find(|item| matches!(item, InlineItem::Text { text, .. } if text == " after"))
        .expect("missing trailing text after link");
    assert_eq!(
        after,
        &InlineItem::Text {
            text: " after".to_owned(),
            style: InlineStyle::default(),
        }
    );

    // Escapes and entities decode through TextSpecial.
    assert!(inlines.contains(&InlineItem::Text {
        text: "*".to_owned(),
        style: InlineStyle::default(),
    }));
    assert!(inlines.contains(&InlineItem::Text {
        text: "&".to_owned(),
        style: InlineStyle::default(),
    }));

    // Inline code style.
    assert!(inlines.contains(&InlineItem::Text {
        text: "code".to_owned(),
        style: InlineStyle {
            code: true,
            ..InlineStyle::default()
        },
    }));

    // Nested strong + em + link.
    assert!(inlines.contains(&InlineItem::Text {
        text: "both".to_owned(),
        style: InlineStyle {
            strong: true,
            em: true,
            link: Some(("/url".to_owned(), Some("ttl".to_owned()))),
            ..InlineStyle::default()
        },
    }));

    // Softbreak & Hardbreak.
    assert!(inlines.contains(&InlineItem::Softbreak));
    assert!(inlines.contains(&InlineItem::Hardbreak));

    // Image alt derived from children.
    assert!(inlines.contains(&InlineItem::Image {
        url: "/img.png".to_owned(),
        title: Some("it".to_owned()),
        alt: "alt em c".to_owned(),
    }));

    // Empty link (Leaf event), Autolink, Raw inline HTML.
    assert!(inlines.contains(&InlineItem::EmptyLink {
        url: "/empty".to_owned(),
        title: None,
    }));
    assert!(inlines.contains(&InlineItem::Text {
        text: "https://example.org".to_owned(),
        style: InlineStyle {
            link: Some(("https://example.org".to_owned(), None)),
            ..InlineStyle::default()
        },
    }));
    assert!(inlines.contains(&InlineItem::RawHtml("<span>".to_owned())));
    assert!(inlines.contains(&InlineItem::RawHtml("</span>".to_owned())));
}

#[test]
fn tables_strikethrough_and_mark() {
    let md = parser_with_cmark_and_extras();
    let input = concat!(
        "| L | C | R | N |\n",
        "| :--- | :---: | ---: | --- |\n",
        "| ~~del~~ | ==hi== | | ok |\n",
    );

    let doc = md.parse(input);
    let blocks = extract_document(&doc);

    assert_eq!(
        blocks,
        vec![NativeBlock::Table {
            alignments: vec![
                ColumnAlignment::Left,
                ColumnAlignment::Center,
                ColumnAlignment::Right,
                ColumnAlignment::None,
            ],
            head: vec![vec![
                vec![InlineItem::Text {
                    text: "L".to_owned(),
                    style: InlineStyle::default(),
                }],
                vec![InlineItem::Text {
                    text: "C".to_owned(),
                    style: InlineStyle::default(),
                }],
                vec![InlineItem::Text {
                    text: "R".to_owned(),
                    style: InlineStyle::default(),
                }],
                vec![InlineItem::Text {
                    text: "N".to_owned(),
                    style: InlineStyle::default(),
                }],
            ]],
            body: vec![vec![
                vec![InlineItem::Text {
                    text: "del".to_owned(),
                    style: InlineStyle {
                        strike: true,
                        ..InlineStyle::default()
                    },
                }],
                vec![InlineItem::Text {
                    text: "hi".to_owned(),
                    style: InlineStyle {
                        mark: true,
                        ..InlineStyle::default()
                    },
                }],
                vec![],
                vec![InlineItem::Text {
                    text: "ok".to_owned(),
                    style: InlineStyle::default(),
                }],
            ]],
        }]
    );
}

#[test]
fn footnotes_and_math_expose_typed_public_nodes() {
    let md = parser_with_cmark_and_extras();
    let input = concat!(
        "First[^n1], again[^n1], inline^[in], math $E=mc^2$.\n\n",
        "$$\na^2 + b^2 = c^2\n$$\n\n",
        "[^n1]: Note body\n",
    );

    let doc = md.parse(input);
    let blocks = extract_document(&doc);

    assert_eq!(blocks.len(), 3);
    assert_eq!(
        blocks[0],
        NativeBlock::Paragraph(vec![
            InlineItem::Text {
                text: "First".to_owned(),
                style: InlineStyle::default(),
            },
            InlineItem::FootnoteRef {
                number: 1,
                sub_id: 1,
            },
            InlineItem::Text {
                text: ", again".to_owned(),
                style: InlineStyle::default(),
            },
            InlineItem::FootnoteRef {
                number: 1,
                sub_id: 2,
            },
            InlineItem::Text {
                text: ", inline".to_owned(),
                style: InlineStyle::default(),
            },
            InlineItem::FootnoteRef {
                number: 2,
                sub_id: 1,
            },
            InlineItem::Text {
                text: ", math ".to_owned(),
                style: InlineStyle::default(),
            },
            InlineItem::MathInline("E=mc^2".to_owned()),
            InlineItem::Text {
                text: ".".to_owned(),
                style: InlineStyle::default(),
            },
        ])
    );

    assert_eq!(
        blocks[1],
        NativeBlock::MathBlock("a^2 + b^2 = c^2".to_owned())
    );

    assert_eq!(
        blocks[2],
        NativeBlock::FootnoteSection(vec![
            NativeFootnoteItem {
                number: 1,
                blocks: vec![NativeBlock::Paragraph(vec![
                    InlineItem::Text {
                        text: "Note body".to_owned(),
                        style: InlineStyle::default(),
                    },
                    InlineItem::FootnoteBackref {
                        number: 1,
                        sub_id: 1,
                    },
                    InlineItem::FootnoteBackref {
                        number: 1,
                        sub_id: 2,
                    },
                ])],
            },
            NativeFootnoteItem {
                number: 2,
                blocks: vec![NativeBlock::Paragraph(vec![
                    InlineItem::Text {
                        text: "in".to_owned(),
                        style: InlineStyle::default(),
                    },
                    InlineItem::FootnoteBackref {
                        number: 2,
                        sub_id: 1,
                    },
                ])],
            },
        ])
    );
}

#[test]
fn custom_application_node_and_unknown_node_fallback() {
    let badge_pair = PairOptions::new("[[", "]]").allow_empty(false);
    let badge_plugin = PluginSpec::new("custom_badge")
        .inline_leaf::<CustomBadge>()
        .marker('[')
        .parse(move |cx| {
            let matched = cx.consume_pair(&badge_pair)?;
            let raw = cx.source_slice(matched.body)?;
            Some(CustomBadge {
                label: raw.to_owned(),
            })
        })
        .ast_only()
        .finish();

    let opaque_pair = PairOptions::new("{{", "}}").allow_empty(false);
    let opaque_plugin = PluginSpec::new("opaque_unknown")
        .inline_leaf::<OpaquePluginNode>()
        .marker('{')
        .parse(move |cx| {
            cx.consume_pair(&opaque_pair)?;
            Some(OpaquePluginNode)
        })
        .ast_only()
        .finish();

    let md = MarkdownIt::builder()
        .plugin(badge_plugin)
        .plugin(opaque_plugin)
        .build();

    let doc = md.parse("See [[beta]] and {{mystery}}");
    let blocks = extract_document(&doc);

    assert_eq!(
        blocks,
        vec![NativeBlock::Paragraph(vec![
            InlineItem::Text {
                text: "See ".to_owned(),
                style: InlineStyle::default(),
            },
            InlineItem::CustomBadge("beta".to_owned()),
            InlineItem::Text {
                text: " and ".to_owned(),
                style: InlineStyle::default(),
            },
            InlineItem::UnknownLeaf(std::any::type_name::<OpaquePluginNode>()),
        ])]
    );
}
