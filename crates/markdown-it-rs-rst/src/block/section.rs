//! Section headings (underline & overline+underline) with dynamic level allocation.

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};
use unicode_width::UnicodeWidthStr;

use crate::options::RstOptions;
use crate::render_util::{PlainTextBlockRenderer, write_close_tag, write_open_tag};

/// A `.rst` section heading.
#[derive(Debug, Clone)]
pub struct Heading {
    /// HTML heading level (`1..=6`).
    pub level: u8,
    /// Adornment punctuation character (e.g. `=`, `-`, `~`).
    pub adornment: char,
    /// Whether the heading also had an overline.
    pub overline: bool,
}

/// A folded `<section>` container produced by [`crate::core::sections::SectionFolder`].
#[derive(Debug, Clone)]
pub struct Section {
    pub level: u8,
    pub id: String,
}

/// Auto-generated section number prefix inserted by `.. sectnum::`.
#[derive(Debug, Clone)]
pub struct SectionNumber {
    pub text: String,
}

struct SectionNumberHtmlRenderer;

impl NodeRenderer<SectionNumber> for SectionNumberHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        num: &SectionNumber,
        _: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        write_open_tag(output, "span", node.attrs(), &[("class", "sectnum")]);
        crate::render_util::write_escaped(output, &num.text);
        write_close_tag(output, "span");
    }
}

struct SectionNumberTextRenderer;

impl NodeRenderer<SectionNumber> for SectionNumberTextRenderer {
    fn render(
        &self,
        _: &Node,
        num: &SectionNumber,
        _: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        output.write_str(&num.text);
    }
}

/// Records the order of heading adornment styles encountered in one document.
#[derive(Debug, Default)]
struct HeadingStyles {
    seen: Vec<(char, bool)>,
}

impl HeadingStyles {
    fn level_for(&mut self, style: (char, bool), initial_level: u8) -> u8 {
        let index = match self.seen.iter().position(|&existing| existing == style) {
            Some(index) => index,
            None => {
                self.seen.push(style);
                self.seen.len() - 1
            }
        };
        let base = initial_level.clamp(1, 6);
        (base as usize + index).min(6) as u8
    }
}

struct HeadingRenderer;

impl NodeRenderer<Heading> for HeadingRenderer {
    fn render(
        &self,
        node: &Node,
        heading: &Heading,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        static TAGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
        let tag = TAGS[(heading.level.clamp(1, 6) - 1) as usize];
        context.cr(output);
        write_open_tag(output, tag, node.attrs(), &[]);
        context.render_children(node.id(), output);
        write_close_tag(output, tag);
        context.cr(output);
    }
}

struct SectionRenderer;

impl NodeRenderer<Section> for SectionRenderer {
    fn render(
        &self,
        node: &Node,
        section: &Section,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        if section.id.is_empty() {
            write_open_tag(output, "section", node.attrs(), &[]);
        } else {
            write_open_tag(output, "section", node.attrs(), &[("id", &section.id)]);
        }
        context.cr(output);
        context.render_children(node.id(), output);
        context.cr(output);
        write_close_tag(output, "section");
        context.cr(output);
    }
}

/// Block rule recognizing `.rst` section titles.
pub struct HeadingScanner;

/// Check whether `line` consists purely of a repeated ASCII punctuation character.
pub(crate) fn parse_adornment(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_end();
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    if !first.is_ascii_punctuation() {
        return None;
    }
    let mut count = 1usize;
    for ch in chars {
        if ch != first {
            return None;
        }
        count += 1;
    }
    Some((first, count))
}

struct HeadingMatch {
    title_line: usize,
    adornment: char,
    overline: bool,
    consumed: usize,
}

fn scan_heading(state: &BlockState<'_>) -> Option<HeadingMatch> {
    let start = state.line();
    if state.line_indent(start) != 0 {
        return None;
    }

    let line0 = state.get_line(start).trim_end();
    if line0.is_empty() {
        return None;
    }

    // Case 1: overline + title + underline.
    if let Some((ch0, len0)) = parse_adornment(line0) {
        if start + 2 < state.line_max()
            && !state.is_empty(start + 1)
            && state.line_indent(start + 2) == 0
        {
            let title = state.get_line(start + 1).trim();
            let line2 = state.get_line(start + 2).trim_end();
            if !title.is_empty()
                && parse_adornment(title).is_none()
                && let Some((ch2, len2)) = parse_adornment(line2)
            {
                let title_len = UnicodeWidthStr::width(title);
                if ch2 == ch0 && len0 >= title_len && len2 >= title_len && len0 >= 2 {
                    return Some(HeadingMatch {
                        title_line: start + 1,
                        adornment: ch0,
                        overline: true,
                        consumed: 3,
                    });
                }
            }
        }
        return None;
    }

    // Explicit markup lines (`.. ...`) cannot be section titles.
    if line0 == ".." || line0.starts_with(".. ") || line0.starts_with("..\t") {
        return None;
    }

    // Case 2: title + underline.
    if start + 1 >= state.line_max()
        || state.is_empty(start + 1)
        || state.line_indent(start + 1) != 0
    {
        return None;
    }

    let (ch, len) = parse_adornment(state.get_line(start + 1))?;
    let title_len = UnicodeWidthStr::width(line0);
    if len < title_len {
        return None;
    }
    if len == 1 && matches!(ch, '-' | '*' | '+') {
        return None;
    }

    Some(HeadingMatch {
        title_line: start,
        adornment: ch,
        overline: false,
        consumed: 2,
    })
}

impl BlockRule for HeadingScanner {
    const NAMES: &'static [&'static str] = &["rst_heading"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        scan_heading(state).map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let matched = scan_heading(state)?;
        let initial_level = state
            .markdown_it()
            .ext
            .get::<RstOptions>()
            .map_or(1, |opts| opts.initial_header_level);
        let level = state
            .root_ext_mut()
            .get_or_insert_default::<HeadingStyles>()
            .level_for((matched.adornment, matched.overline), initial_level);

        let (content, mapping) = state.get_lines(
            matched.title_line,
            matched.title_line + 1,
            state.block_indent(),
            false,
        );
        let node = state.document.create_node(Heading {
            level,
            adornment: matched.adornment,
            overline: matched.overline,
        });
        let pending = state.pending_inline(content, mapping);
        state.document.push_child(node, pending);

        Some((Some(node), matched.consumed))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block.add_rule::<HeadingScanner>();
    md.add_renderer::<Heading, _>("html", HeadingRenderer);
    md.add_renderer::<Heading, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<Section, _>("html", SectionRenderer);
    md.add_renderer::<Section, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<SectionNumber, _>("html", SectionNumberHtmlRenderer);
    md.add_renderer::<SectionNumber, _>("text", SectionNumberTextRenderer);
}
