//! HTML inline syntax from CommonMark
//!
//! <https://spec.commonmark.org/0.30/#raw-html>
use smallstr::SmallStr;

use super::anchor_delta;
use super::utils::regexps::HTML_OPEN_CLOSE_TAG_RE;
use crate::MarkdownIt;
use crate::document::Node;
use crate::parser::inline::{InlineRule, InlineState};
use crate::render::{NodeRenderer, RenderContext};

pub fn add(md: &mut MarkdownIt) {
    crate::parser::inline::add_filtered_scan_hook(
        md,
        special_html_scan_hook,
        source_has_special_html,
    );
    md.inline.add_rule::<HtmlInlineScanner>();
    md.add_renderer::<HtmlInline, _>("html", HtmlInlineRenderer);
    md.add_renderer::<HtmlInline, _>("text", HtmlInlineRenderer);
}

/// Source-wide state for special HTML scanning.
#[derive(Debug, Default)]
struct HtmlSpecialScan {
    /// Cached `<!/<?` starts, shared across nested inline sessions.
    starts: Option<Vec<usize>>,
}

/// `<!/<?` positions that can disable special HTML for the whole source.
fn special_html_starts(source: &str) -> impl Iterator<Item = usize> + '_ {
    let bytes = source.as_bytes();
    memchr::memchr_iter(b'<', bytes).filter(|&pos| matches!(bytes.get(pos + 1), Some(b'!' | b'?')))
}

fn source_has_special_html(source: &str) -> bool {
    special_html_starts(source).next().is_some()
}

fn special_html_scan_hook(state: &InlineState<'_>, start: usize, end: usize) -> bool {
    if state.special_scan_disabled() {
        return false;
    }

    let mut shared = state.shared_ext();
    let scan = shared.get_or_insert_default::<HtmlSpecialScan>();
    let starts = scan
        .starts
        .get_or_insert_with(|| special_html_starts(&state.src).collect());
    let next = starts.partition_point(|&pos| pos <= start);
    starts.get(next).is_some_and(|&pos| pos < end)
}

#[derive(Debug)]
pub struct HtmlInline {
    content: SmallStr,
}

impl HtmlInline {
    /// Create a raw inline HTML payload.
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: SmallStr::from_string(content.into()),
        }
    }

    #[inline]
    pub(crate) fn from_str(content: &str) -> Self {
        Self {
            content: SmallStr::from_str_slice(content),
        }
    }

    /// Borrow the raw inline HTML.
    pub fn as_str(&self) -> &str {
        self.content.as_str()
    }

    /// Replace the raw inline HTML.
    pub fn set_content(&mut self, content: impl Into<String>) {
        self.content = SmallStr::from_string(content.into());
    }
}

struct HtmlInlineRenderer;

impl NodeRenderer<HtmlInline> for HtmlInlineRenderer {
    fn render(
        &self,
        _: &Node,
        value: &HtmlInline,
        _: &mut RenderContext<'_>,
        output: &mut crate::render::Writer,
    ) {
        output.write_str(&value.content);
    }
}

#[doc(hidden)]
pub struct HtmlInlineScanner;

impl InlineRule for HtmlInlineScanner {
    const MARKER: char = '<';
    const NAMES: &'static [&'static str] = &["html_inline"];

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        let matched = scan_html_inline(state)?;
        state.link_level = state
            .link_level
            .checked_add(matched.link_level_delta)
            .expect("check link level overflow");
        update_html_link_depth(state, matched.html_link_delta);
        Some(matched.consumed)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<crate::document::NodeId>, usize)> {
        let matched = scan_html_inline(state)?;

        state.link_level += matched.link_level_delta;
        update_html_link_depth(state, matched.html_link_delta);

        let (source, document) = state.remaining_and_document();

        Some((
            Some(document.create_node(HtmlInline::from_str(&source[..matched.consumed]))),
            matched.consumed,
        ))
    }
}

fn update_html_link_depth(state: &mut InlineState<'_>, delta: i32) {
    if delta > 0 {
        state.html_link_depth = state.html_link_depth.saturating_add(delta as u32);
    } else if delta < 0 {
        state.html_link_depth = state.html_link_depth.saturating_sub(delta.unsigned_abs());
    }
}

struct HtmlInlineMatch {
    consumed: usize,
    link_level_delta: i32,
    html_link_delta: i32,
}

fn scan_html_inline(state: &mut InlineState<'_>) -> Option<HtmlInlineMatch> {
    let pos = state.pos;
    let pos_max = state.pos_max;

    // Keep the same minimum length as markdown-it: `<` plus two bytes.
    if pos + 2 >= pos_max {
        return None;
    }

    let second = state.src.as_bytes()[pos + 1];
    let end = if second == b'!' || second == b'?' {
        scan_special(state, pos)?
    } else if second == b'/' || second.is_ascii_alphabetic() {
        let rest = &state.src[pos..pos_max];
        let len = match scan_open_close_tag_ascii(rest) {
            TagScan::Matched(len) => len,
            TagScan::NoMatch => return None,
            TagScan::Fallback => HTML_OPEN_CLOSE_TAG_RE.find(rest)?.len(),
        };
        pos + len
    } else {
        return None;
    };

    let capture = &state.src[pos..end];
    let link_level_delta = anchor_delta(capture);
    let html_link_delta = if link_level_delta != 0 {
        link_level_delta
    } else if capture.eq_ignore_ascii_case("<a/>") {
        // HTML5 parses `<a/>` as an opening anchor tag; keep `link_level`
        // aligned with markdown-it while still preventing nested anchors.
        1
    } else {
        0
    };
    Some(HtmlInlineMatch {
        consumed: capture.len(),
        link_level_delta,
        html_link_delta,
    })
}

enum TagScan {
    Matched(usize),
    NoMatch,
    Fallback,
}

#[inline]
fn is_ascii_js_whitespace(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

#[inline]
fn is_unquoted_attr_ascii(b: u8) -> bool {
    b > 0x20 && b < 0x80 && !matches!(b, b'"' | b'\'' | b'=' | b'<' | b'>' | b'`')
}

/// Fast ASCII scanner matching `HTML_OPEN_CLOSE_TAG_RE`.
///
/// Falls back to the regex if any non-ASCII byte is encountered outside quoted
/// attribute values, preserving exact JavaScript Unicode whitespace semantics
/// (including backtracking between unquoted values and Unicode whitespace).
fn scan_open_close_tag_ascii(rest: &str) -> TagScan {
    let bytes = rest.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'<' {
        return TagScan::NoMatch;
    }

    let closing = bytes[1] == b'/';
    let start = if closing { 2 } else { 1 };
    if !bytes[start].is_ascii_alphabetic() {
        return TagScan::NoMatch;
    }
    let mut i = start + 1;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }

    let mut had_ws = skip_ascii_whitespace(bytes, &mut i);
    loop {
        match bytes.get(i) {
            Some(b'>') => return TagScan::Matched(i + 1),
            Some(b'/') if !closing && bytes.get(i + 1) == Some(&b'>') => {
                return TagScan::Matched(i + 2);
            }
            Some(&b) if b >= 0x80 => return TagScan::Fallback,
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'_' | b':') if !closing && had_ws => {}
            _ => return TagScan::NoMatch,
        }

        // Attribute name: `[a-zA-Z_:][a-zA-Z0-9:._-]*`
        i += 1;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b':' | b'.' | b'_' | b'-'))
        {
            i += 1;
        }

        // For a boolean attribute the whitespace separates the next attribute.
        had_ws = skip_ascii_whitespace(bytes, &mut i);
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        skip_ascii_whitespace(bytes, &mut i);
        match bytes.get(i) {
            Some(&quote @ (b'\'' | b'"')) => {
                let Some(offset) = memchr::memchr(quote, &bytes[i + 1..]) else {
                    return TagScan::NoMatch;
                };
                i += offset + 2;
            }
            Some(&b) if is_unquoted_attr_ascii(b) => {
                i += 1;
                while i < bytes.len() && is_unquoted_attr_ascii(bytes[i]) {
                    i += 1;
                }
            }
            Some(&b) if b >= 0x80 => return TagScan::Fallback,
            _ => return TagScan::NoMatch,
        }
        had_ws = skip_ascii_whitespace(bytes, &mut i);
    }
}

#[inline]
fn skip_ascii_whitespace(bytes: &[u8], pos: &mut usize) -> bool {
    let start = *pos;
    while *pos < bytes.len() && is_ascii_js_whitespace(bytes[*pos]) {
        *pos += 1;
    }
    *pos != start
}

/// Scan comments, CDATA sections, processing instructions, and declarations.
///
/// This mirrors markdown-it's `scanSpecial`: a missing terminator disables all
/// later special HTML tokens for the rest of this inline source. Short comments
/// (`<!-->` and `<!--->`) bypass that cutoff, as they do in markdown-it.
fn scan_special(state: &mut InlineState<'_>, pos: usize) -> Option<usize> {
    let pos_max = state.pos_max;
    let src = &state.src;
    let rest = &src[pos..pos_max];

    let (start, terminator) = if rest.starts_with("<!--") {
        // `<!-->` and `<!--->` are complete short comments.
        if rest.as_bytes().get(4) == Some(&b'>') {
            return Some(pos + 5);
        }
        if rest.as_bytes().get(4) == Some(&b'-') && rest.as_bytes().get(5) == Some(&b'>') {
            return Some(pos + 6);
        }
        (pos + 4, "-->")
    } else if rest.starts_with("<![CDATA[") {
        (pos + 9, "]]>")
    } else if rest.as_bytes().get(1) == Some(&b'?') {
        (pos + 2, "?>")
    } else if rest.as_bytes().get(2).is_some_and(u8::is_ascii_alphabetic) {
        (pos + 3, ">")
    } else {
        return None;
    };

    if state.special_scan_disabled() {
        return None;
    }

    let Some(offset) = src[start..pos_max].find(terminator) else {
        state.disable_special_scan();
        return None;
    };

    Some(start + offset + terminator.len())
}

#[cfg(test)]
mod tests {
    fn render(input: &str) -> String {
        let md = &mut crate::MarkdownIt::empty();
        crate::plugins::cmark::add(md);
        crate::plugins::html::add(md);
        md.render(input)
    }

    #[test]
    fn comment_allows_internal_double_hyphens() {
        assert_eq!(
            render("foo <!-- this is a --\ncomment - with hyphens -->"),
            "<p>foo <!-- this is a --\ncomment - with hyphens --></p>\n",
        );
    }

    #[test]
    fn supports_short_comment_forms() {
        assert_eq!(
            render("foo <!--> foo -->\n\nfoo <!---> foo -->"),
            "<p>foo <!--> foo --&gt;</p>\n<p>foo <!---> foo --&gt;</p>\n",
        );
    }

    #[test]
    fn declaration_requires_only_an_initial_ascii_letter() {
        for declaration in [
            r"<!ELEMENc\T br EMPTY>",
            "<!bar baz>",
            "<!A>",
            "<!a>",
            "<!DOCTYPEhtml>",
            "<!a\\* &amp;\nbody>",
        ] {
            assert_eq!(
                render(&format!("foo {declaration}\n")),
                format!("<p>foo {declaration}</p>\n"),
            );
        }
    }

    #[test]
    fn declaration_rejects_non_ascii_initial_letters_and_missing_closers() {
        for (input, expected) in [
            ("foo <!>", "<p>foo &lt;!&gt;</p>\n"),
            ("foo <!1>", "<p>foo &lt;!1&gt;</p>\n"),
            ("foo <! A>", "<p>foo &lt;! A&gt;</p>\n"),
            ("foo <!é>", "<p>foo &lt;!é&gt;</p>\n"),
            ("foo <!a", "<p>foo &lt;!a</p>\n"),
            ("foo <!a> tail >", "<p>foo <!a> tail &gt;</p>\n"),
        ] {
            assert_eq!(render(input), expected);
        }
    }

    #[test]
    fn comment_closer_may_overlap_internal_hyphens() {
        for comment in ["<!----->", "<!------>", "<!------------>"] {
            assert_eq!(
                render(&format!("foo {comment}")),
                format!("<p>foo {comment}</p>\n"),
            );
        }
    }

    #[test]
    fn failed_special_html_disables_later_special_html() {
        assert_eq!(render("~<?<!a>"), "<p>~&lt;?&lt;!a&gt;</p>\n",);
        assert_eq!(render("[<??><?3"), "<p>[&lt;??&gt;&lt;?3</p>\n",);
    }

    #[test]
    fn failed_link_scans_disable_special_html_with_parentheses() {
        for html in ["<!a>", "<??>", "<!--ok-->", "<![CDATA[ok]]>"] {
            for prefix in ["[", "!["] {
                for references in ["", "\n\n[r]: /url"] {
                    let input = format!("{prefix}{html}(<?l{references}");
                    let escaped = crate::render::escape_html(html);
                    assert_eq!(
                        render(&input),
                        format!("<p>{prefix}{escaped}(&lt;?l</p>\n"),
                        "{input:?}",
                    );
                }
            }
        }
    }

    #[test]
    fn short_comments_bypass_disabled_special_html() {
        assert_eq!(render("a <?x <!--> y"), "<p>a &lt;?x <!--> y</p>\n",);
    }

    #[test]
    fn ascii_tag_scanner_matches_open_close_tag_regex() {
        use super::{HTML_OPEN_CLOSE_TAG_RE, TagScan, scan_open_close_tag_ascii};

        let cases = [
            "<a>",
            "<a/>",
            "<a />",
            "<a-1>",
            "<A1-b>",
            "<1a>",
            "<a_b>",
            "</a>",
            "</a >",
            "</a\t\n>",
            "</a/>",
            "</a x>",
            "</a\u{00a0}>",
            "</a\u{feff}>",
            "</a\u{0085}>",
            "<span class=\"x\" id='y' data-a:b.c_1=val disabled>",
            "<span class = \"a b\"  id = 'c'  foo = bar/baz />",
            "<a title=\"你好世界\" data='🚀'>",
            "<input disabled checked  readonly >",
            "<input disabled checked = 'x' readonly/>",
            "<a foo=bar/>",
            "<a foo=/>",
            "<a foo=\"bar\"baz>",
            "<a foo='unclosed>",
            "<a foo=\"unclosed>",
            "<a foo=>",
            "<a foo= >",
            "<a foo=bar`baz>",
            "<a foo=bar<baz>",
            "<a foo=bar=baz>",
            "<a foo=bar\x1f>",
            "<a foo=bar\x7f>",
            "<a\u{00a0}href=\"x\">",
            "<a\u{0085}href=\"x\">",
            "<a foo=bar\u{00a0}baz=\"1\">",
            "<a foo=\u{00a0}bar>",
            "<a foo\u{00a0}=\u{00a0}\"1\">",
            "<a foo=你好>",
            "<a foo=bar> trailing >",
            "<br>next",
            "<!-- comment -->",
            "<!DOCTYPE html>",
            "<?pi?>",
            "<",
            "<>",
            "</>",
            "<a",
            "</a",
        ];

        for case in cases {
            let expected = HTML_OPEN_CLOSE_TAG_RE.find(case).map(|m| m.len());
            let actual = match scan_open_close_tag_ascii(case) {
                TagScan::Matched(len) => Some(len),
                TagScan::NoMatch => None,
                TagScan::Fallback => HTML_OPEN_CLOSE_TAG_RE.find(case).map(|m| m.len()),
            };
            assert_eq!(actual, expected, "mismatch for {case:?}");
        }
    }
}
