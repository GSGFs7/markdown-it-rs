//! HTML block syntax from CommonMark
//!
//! <https://spec.commonmark.org/0.30/#html-blocks>
use std::sync::LazyLock;

use regex::Regex;

use super::html_inline::{TagScan, scan_open_close_tag_ascii};
use super::utils::blocks::*;
use super::utils::regexps::*;
use crate::MarkdownIt;
use crate::common::utils::{is_js_blank, starts_with_js_whitespace};
use crate::document::{Node, NodeId};
use crate::parser::block::{BlockRule, BlockState};
use crate::render::{NodeRenderer, RenderContext};

#[derive(Debug)]
pub struct HtmlBlock {
    content: String,
}

impl HtmlBlock {
    /// Create a raw HTML block payload.
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
        }
    }

    /// Borrow the raw HTML.
    pub fn as_str(&self) -> &str {
        &self.content
    }

    /// Replace the raw HTML.
    pub fn set_content(&mut self, content: impl Into<String>) {
        self.content = content.into();
    }
}

struct HtmlBlockRenderer;

impl NodeRenderer<HtmlBlock> for HtmlBlockRenderer {
    fn render(
        &self,
        _: &Node,
        value: &HtmlBlock,
        _: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        output.write_str(&value.content);
    }
}

struct HtmlBlockTextRenderer;

impl NodeRenderer<HtmlBlock> for HtmlBlockTextRenderer {
    fn render(
        &self,
        _: &Node,
        value: &HtmlBlock,
        context: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        context.cr(output);
        output.write_str(&value.content);
        context.cr(output);
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.block.add_rule::<HtmlBlockScanner>();
    md.add_renderer::<HtmlBlock, _>("html", HtmlBlockRenderer);
    md.add_renderer::<HtmlBlock, _>("text", HtmlBlockTextRenderer);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HtmlBlockKind {
    /// `<script>`, `<pre>`, `<style>`, `<textarea>`
    Type1,
    /// `<!-- ... -->`
    Type2,
    /// `<? ... ?>`
    Type3,
    /// `<![A-Za-z] ... >`
    Type4,
    /// `<![CDATA[ ... ]]>`
    Type5,
    /// Block-level HTML tags (`HTML_BLOCKS`), terminated by a blank line
    Type6,
    /// Complete open or close tag followed only by whitespace, terminated by a blank line
    Type7,
}

static HTML_TYPE7_OPEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    let open_close_tag_re = HTML_OPEN_CLOSE_TAG_RE.as_str();
    Regex::new(&format!("{open_close_tag_re}{HTML_WHITESPACE}*$")).unwrap()
});

impl HtmlBlockKind {
    const TYPE1_TAGS: [&'static [u8]; 4] = [b"pre", b"style", b"script", b"textarea"];

    fn detect(line_text: &str, allow_type7: bool) -> Option<Self> {
        let bytes = line_text.as_bytes();
        if bytes.first() != Some(&b'<') {
            return None;
        }

        match *bytes.get(1)? {
            b'!' => {
                if bytes.starts_with(b"<!--") {
                    Some(Self::Type2)
                } else if bytes.get(2).is_some_and(u8::is_ascii_alphabetic) {
                    Some(Self::Type4)
                } else if bytes.starts_with(b"<![CDATA[") {
                    Some(Self::Type5)
                } else {
                    None
                }
            }
            b'?' => Some(Self::Type3),
            b'/' => {
                if Self::matches_type6_open(line_text) {
                    Some(Self::Type6)
                } else if allow_type7 && Self::matches_type7_open(line_text) {
                    Some(Self::Type7)
                } else {
                    None
                }
            }
            b if b.is_ascii_alphabetic() => {
                if Self::matches_type1_open(line_text) {
                    Some(Self::Type1)
                } else if Self::matches_type6_open(line_text) {
                    Some(Self::Type6)
                } else if allow_type7 && Self::matches_type7_open(line_text) {
                    Some(Self::Type7)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn is_close(self, line_text: &str) -> bool {
        let bytes = line_text.as_bytes();
        match self {
            Self::Type1 => Self::matches_type1_close(bytes),
            Self::Type2 => memchr::memchr_iter(b'>', bytes)
                .any(|p| p >= 2 && bytes[p - 2] == b'-' && bytes[p - 1] == b'-'),
            Self::Type3 => {
                memchr::memchr_iter(b'?', bytes).any(|p| bytes.get(p + 1) == Some(&b'>'))
            }
            Self::Type4 => memchr::memchr(b'>', bytes).is_some(),
            Self::Type5 => {
                memchr::memchr_iter(b']', bytes).any(|p| bytes.get(p + 1..p + 3) == Some(b"]>"))
            }
            Self::Type6 | Self::Type7 => bytes.is_empty(),
        }
    }

    fn matches_type1_open(line_text: &str) -> bool {
        let bytes = line_text.as_bytes();
        let rest = &bytes[1..];
        let Some(tag) = Self::TYPE1_TAGS
            .into_iter()
            .find(|tag| rest.len() >= tag.len() && rest[..tag.len()].eq_ignore_ascii_case(tag))
        else {
            return false;
        };
        let after = 1 + tag.len();
        after == bytes.len()
            || bytes[after] == b'>'
            || starts_with_js_whitespace(&line_text[after..])
    }

    fn matches_type1_close(bytes: &[u8]) -> bool {
        for pos in memchr::memchr_iter(b'<', bytes) {
            if bytes.get(pos + 1) != Some(&b'/') {
                continue;
            }

            let rest = &bytes[pos + 2..];
            if Self::TYPE1_TAGS.into_iter().any(|tag| {
                rest.len() > tag.len()
                    && rest[tag.len()] == b'>'
                    && rest[..tag.len()].eq_ignore_ascii_case(tag)
            }) {
                return true;
            }
        }
        false
    }

    fn matches_type6_open(line_text: &str) -> bool {
        let bytes = line_text.as_bytes();
        let name_start = if bytes.get(1) == Some(&b'/') { 2 } else { 1 };
        let mut name_end = name_start;
        let max_end = bytes.len().min(name_start + MAX_HTML_BLOCK_NAME_LEN);
        while name_end < max_end && bytes[name_end].is_ascii_alphanumeric() {
            name_end += 1;
        }
        let name_len = name_end - name_start;
        if name_len == 0 {
            return false;
        }

        let valid_terminator = name_end == bytes.len()
            || bytes[name_end] == b'>'
            || (bytes[name_end] == b'/' && bytes.get(name_end + 1) == Some(&b'>'))
            || starts_with_js_whitespace(&line_text[name_end..]);
        if !valid_terminator {
            return false;
        }

        let mut lower = [0u8; MAX_HTML_BLOCK_NAME_LEN];
        for (dst, &src) in lower[..name_len]
            .iter_mut()
            .zip(&bytes[name_start..name_end])
        {
            *dst = src.to_ascii_lowercase();
        }
        let name = std::str::from_utf8(&lower[..name_len]).unwrap();
        HTML_BLOCKS.binary_search(&name).is_ok()
    }

    fn matches_type7_open(line_text: &str) -> bool {
        match scan_open_close_tag_ascii(line_text) {
            TagScan::Matched(len) => is_js_blank(&line_text[len..]),
            TagScan::NoMatch => false,
            TagScan::Fallback => HTML_TYPE7_OPEN_RE.is_match(line_text),
        }
    }
}

#[doc(hidden)]
pub struct HtmlBlockScanner;

impl HtmlBlockScanner {
    fn get_kind(
        line_text: &str,
        indent: i32,
        max_indent: i32,
        allow_type7: bool,
    ) -> Option<HtmlBlockKind> {
        if indent >= max_indent {
            return None;
        }
        HtmlBlockKind::detect(line_text, allow_type7)
    }

    fn end_line<'a>(
        kind: HtmlBlockKind,
        start_line: usize,
        line_max: usize,
        get_line: impl Fn(usize) -> (&'a str, i32),
    ) -> usize {
        let mut next_line = start_line + 1;

        // If we are here - we detected HTML block.
        // Let's roll down till block end.
        if !kind.is_close(get_line(start_line).0) {
            while next_line < line_max {
                let (line_text, indent) = get_line(next_line);

                // Blank lines may occur inside explicitly terminated HTML
                // blocks. A non-empty negative-indent line, however, has left
                // the current list or blockquote container.
                if indent < 0 && !line_text.is_empty() {
                    break;
                }

                if kind.is_close(line_text) {
                    if !line_text.is_empty() {
                        next_line += 1;
                    }
                    break;
                }

                next_line += 1;
            }
        }
        next_line
    }
}

impl BlockRule for HtmlBlockScanner {
    const MARKERS: &'static [char] = &['<'];
    const NAMES: &'static [&'static str] = &["html_block"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        Self::get_kind(
            state.get_line(state.line),
            state.line_indent(state.line),
            state.md.max_indent,
            false,
        )
        .map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let kind = Self::get_kind(
            state.get_line(state.line),
            state.line_indent(state.line),
            state.md.max_indent,
            true,
        )?;
        let start_line = state.line;
        let next_line = Self::end_line(kind, start_line, state.line_max, |line| {
            (state.get_line(line), state.line_indent(line))
        });

        // Preserve a final line break only when it exists in the source.
        let keep_last_lf = state.line_offsets[next_line - 1].line_end() < state.src.len();
        let (content, _) = state.get_lines(start_line, next_line, state.blk_indent, keep_last_lf);
        // The block tokenizer assigns the source map for the consumed lines.
        Some((
            Some(state.document.create_node(HtmlBlock::new(content))),
            next_line - start_line,
        ))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn html_blocks_after_tight_list_text_do_not_insert_a_line_break() {
        let mut md = crate::MarkdownIt::empty();
        crate::plugins::cmark::add(&mut md);
        crate::plugins::html::add(&mut md);

        for max_nesting in [3, 100] {
            md.max_nesting = max_nesting;
            for (source, expected) in [
                ("1. a\n    <!--", "<ol>\n<li>a <!--</li>\n</ol>\n"),
                ("1. a\n    <!--\n", "<ol>\n<li>a <!--\n</li>\n</ol>\n"),
                (
                    "- a\n  <!-- comment -->",
                    "<ul>\n<li>a<!-- comment --></li>\n</ul>\n",
                ),
                ("1. a\n    <div>", "<ol>\n<li>a <div></li>\n</ol>\n"),
                ("1. a\n    <?x?>", "<ol>\n<li>a <?x?></li>\n</ol>\n"),
                (
                    "- <div>\n- foo\n",
                    "<ul>\n<li>\n<div>\n</li>\n<li>foo</li>\n</ul>\n",
                ),
                (
                    "1. a\n\n    <!--",
                    "<ol>\n<li>\n<p>a</p>\n <!--</li>\n</ol>\n",
                ),
                (
                    "1. i&9文\t\n    <!--\n!c😀;    a\n\n    b\n    -->\n    c\n",
                    "<ol>\n<li>i&amp;9文 <!--\n</li>\n</ol>\n<p>!c😀;    a</p>\n<pre><code>b\n--&gt;\nc\n</code></pre>\n",
                ),
            ] {
                assert_eq!(
                    md.render(source),
                    expected,
                    "source={source:?}, max_nesting={max_nesting}"
                );
            }
        }
    }

    #[test]
    fn preserves_html_block_final_line_break() {
        let mut md = crate::MarkdownIt::empty();
        crate::plugins::cmark::add(&mut md);
        crate::plugins::html::add(&mut md);

        for source in [
            "<div>",
            "<div>\n",
            "<script>\ntext\n</script>",
            "<script>\ntext\n</script>\n",
            "<!-- comment -->",
            "<!-- comment -->\n",
            "<?instruction?>",
            "<!DOCTYPE html>",
            "<![CDATA[text]]>",
            "<custom>",
        ] {
            assert_eq!(md.render(source), source, "source={source:?}");
        }
        assert_eq!(
            md.render("<div>\n\n*text*\n</div>"),
            "<div>\n<p><em>text</em></p>\n</div>"
        );
        assert_eq!(md.render("<div>\r\n"), "<div>\n");
    }

    #[test]
    fn quoted_html_preserves_final_line_break() {
        let mut md = crate::MarkdownIt::empty();
        crate::plugins::cmark::add(&mut md);
        crate::plugins::html::add(&mut md);

        for html in [
            "<div>",
            "<script>text</script>",
            "<!-- comment -->",
            "<?instruction?>",
            "<!DOCTYPE html>",
            "<![CDATA[text]]>",
            "<custom>",
        ] {
            for newline in ["", "\n", "\r\n"] {
                let source = format!("> {html}{newline}");
                let trailing = if newline.is_empty() { "" } else { "\n" };
                assert_eq!(
                    md.render(&source),
                    format!("<blockquote>\n{html}{trailing}</blockquote>\n"),
                    "source={source:?}"
                );
            }
        }
        for (source, expected) in [
            (
                "> > <div>",
                "<blockquote>\n<blockquote>\n<div></blockquote>\n</blockquote>\n",
            ),
            (
                "> text\n>\n> <div>",
                "<blockquote>\n<p>text</p>\n<div></blockquote>\n",
            ),
            ("> text", "<blockquote>\n<p>text</p>\n</blockquote>\n"),
            (">", "<blockquote></blockquote>\n"),
        ] {
            assert_eq!(md.render(source), expected, "source={source:?}");
        }
    }

    #[test]
    fn html_block_byte_scanners_cover_all_seven_types_and_edge_cases() {
        use super::{HTML_BLOCKS, HtmlBlockKind, HtmlBlockScanner};

        assert!(
            HTML_BLOCKS.windows(2).all(|w| w[0] < w[1]),
            "HTML_BLOCKS must stay sorted for binary search"
        );

        for (line, expected_run, expected_check) in [
            ("<PRE>", Some(HtmlBlockKind::Type1), true),
            (
                "<script\u{00a0}type=\"x\">",
                Some(HtmlBlockKind::Type1),
                true,
            ),
            ("<style", Some(HtmlBlockKind::Type1), true),
            ("<textarea>", Some(HtmlBlockKind::Type1), true),
            ("<pre/>", Some(HtmlBlockKind::Type7), false),
            ("<!-- comment", Some(HtmlBlockKind::Type2), true),
            ("<?xml", Some(HtmlBlockKind::Type3), true),
            ("<!DOCTYPE html>", Some(HtmlBlockKind::Type4), true),
            ("<![CDATA[x", Some(HtmlBlockKind::Type5), true),
            ("<DIV>", Some(HtmlBlockKind::Type6), true),
            ("</blockquote/>", Some(HtmlBlockKind::Type6), true),
            ("<p\u{2003}id=1>", Some(HtmlBlockKind::Type6), true),
            ("<div-custom>", Some(HtmlBlockKind::Type7), false),
            (
                "<span class=\"中文\">\u{feff}",
                Some(HtmlBlockKind::Type7),
                false,
            ),
            (
                "<span\u{00a0}class=\"a\">",
                Some(HtmlBlockKind::Type7),
                false,
            ),
            ("<span>text</span>", None, false),
            ("<123>", None, false),
            ("<!123>", None, false),
        ] {
            assert_eq!(
                HtmlBlockScanner::get_kind(line, 0, 4, true),
                expected_run,
                "run line={line:?}"
            );
            assert_eq!(
                HtmlBlockScanner::get_kind(line, 0, 4, false).is_some(),
                expected_check,
                "check line={line:?}"
            );
        }

        assert!(HtmlBlockKind::Type1.is_close("foo </SCRIPT> bar"));
        assert!(!HtmlBlockKind::Type1.is_close("foo </script > bar"));
        assert!(HtmlBlockKind::Type2.is_close("a --> b"));
        assert!(!HtmlBlockKind::Type2.is_close("a -> b"));
        assert!(HtmlBlockKind::Type3.is_close("a ?> b"));
        assert!(HtmlBlockKind::Type4.is_close("a > b"));
        assert!(HtmlBlockKind::Type5.is_close("a ]]> b"));
        assert!(HtmlBlockKind::Type6.is_close(""));
        assert!(!HtmlBlockKind::Type6.is_close(" "));
    }
}
