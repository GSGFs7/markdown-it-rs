//! Inline (`$...$`) and block (`$$`) math.
//!
//! Renders inline math inside `<span class="math-inline">` and block math inside
//! `<div class="math-block">`. Without the `katex` feature, the raw TeX source is
//! HTML-escaped verbatim (suitable for client-side KaTeX/MathJax).
//!
//! With the `katex` feature enabled, HTML rendering uses `katex-rs` 0.4 (tracking
//! KaTeX 0.19.1); pages displaying this HTML must load matching KaTeX CSS and fonts.
//!
//! ```rust
//! let mut md = markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(&mut md);
//! markdown_it::plugins::extra::math::add(&mut md);
//!
//! let html = md.render("$E=mc^2$\n\n$$\na^2 + b^2 = c^2\n$$");
//! assert!(html.contains(r#"class="math-inline""#));
//! assert!(html.contains(r#"class="math-block""#));
//! ```

use crate::MarkdownIt;
use crate::document::{Node, NodeId, NodeValue};
use crate::parser::block::{BlockRule, BlockState};
use crate::parser::inline::{InlineRule, InlineState};
use crate::render::{
    NodeRenderer,
    RenderContext,
    Writer,
    write_html_close,
    write_html_open,
    write_html_text,
};

/// Register inline (`$...$`) and block (`$$`) math rules and renderers.
pub fn add(md: &mut MarkdownIt) {
    md.block.add_rule::<MathBlockScanner>();
    md.inline.add_rule::<MathInlineScanner>();
    for (format, text) in [("html", false), ("text", true)] {
        md.add_renderer::<MathBlock, _>(format, MathRenderer { block: true, text });
        md.add_renderer::<MathInline, _>(format, MathRenderer { block: false, text });
    }
}

// --- AST nodes ---

/// Block AST node for display math (`$$...$$`).
#[derive(Debug)]
pub struct MathBlock {
    content: String,
}

impl MathBlock {
    /// Create a block math payload from raw TeX source.
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
        }
    }

    /// Borrow the raw TeX source.
    pub fn as_str(&self) -> &str {
        &self.content
    }

    /// Replace the raw TeX source.
    pub fn set_content(&mut self, content: impl Into<String>) {
        self.content = content.into();
    }
}

impl AsRef<str> for MathBlock {
    fn as_ref(&self) -> &str {
        &self.content
    }
}

/// Inline AST node for inline math (`$...$`).
#[derive(Debug)]
pub struct MathInline {
    content: String,
}

impl MathInline {
    /// Create an inline math payload from raw TeX source.
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
        }
    }

    /// Borrow the raw TeX source.
    pub fn as_str(&self) -> &str {
        &self.content
    }

    /// Replace the raw TeX source.
    pub fn set_content(&mut self, content: impl Into<String>) {
        self.content = content.into();
    }
}

impl AsRef<str> for MathInline {
    fn as_ref(&self) -> &str {
        &self.content
    }
}

// --- block scanner ---

#[doc(hidden)]
pub struct MathBlockScanner;

impl MathBlockScanner {
    fn is_opening_fence(state: &BlockState<'_>) -> bool {
        state.line_indent(state.line) < state.md.max_indent
            && state.get_line(state.line).trim_end() == "$$"
    }

    fn scan_closing_line(state: &BlockState<'_>) -> (usize, usize) {
        let mut next_line = state.line + 1;
        while next_line < state.line_max {
            let text = state.get_line(next_line);
            if !text.is_empty() && state.line_indent(next_line) < 0 {
                break;
            }
            if text.trim() == "$$" {
                return (next_line, next_line - state.line + 1);
            }
            next_line += 1;
        }
        (next_line, next_line - state.line)
    }
}

impl BlockRule for MathBlockScanner {
    const MARKERS: &'static [char] = &['$'];
    const NAMES: &'static [&'static str] = &["math_block"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        Self::is_opening_fence(state).then_some(())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        <Self as BlockRule>::check(state)?;
        let (end, consumed) = Self::scan_closing_line(state);
        let indent = state.line_offsets[state.line].indent_nonspace;
        let (content, _) = state.get_lines(state.line + 1, end, indent as usize, false);
        Some((
            Some(state.document.create_node(MathBlock {
                content: content.trim().to_owned(),
            })),
            consumed,
        ))
    }
}

// --- inline scanner ---

#[doc(hidden)]
pub struct MathInlineScanner;

impl InlineRule for MathInlineScanner {
    const MARKER: char = '$';
    const NAMES: &'static [&'static str] = &["math_inline"];

    fn check(context: &mut InlineState<'_>) -> Option<usize> {
        let content = inline_scan::scan_content(context)?;
        Some(content.end + 1 - context.pos)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let content_range = inline_scan::scan_content(state)?;
        let consumed = content_range.end + 1 - state.pos;
        let content = state.src[content_range].to_owned();
        Some((
            Some(state.document.create_node(MathInline { content })),
            consumed,
        ))
    }
}

mod inline_scan {
    use std::ops::Range;

    use crate::parser::inline::InlineState;

    pub(super) const FAST_SCAN_BYTES: usize = 64;

    pub(super) fn scan_content(state: &mut InlineState<'_>) -> Option<Range<usize>> {
        let start = state.pos;
        let end = state.pos_max;
        let src = state.src.as_ref();
        if end - start < 3
            || src.as_bytes()[start] != b'$'
            || src[start + 1..end].starts_with(char::is_whitespace)
        {
            return None;
        }

        let search_from = start + 2;
        if NoCloserCache::covers(state, search_from, end) {
            return None;
        }

        let fast_end = end.min(search_from.saturating_add(FAST_SCAN_BYTES));
        if let Some(closer) = find_valid_closer(src, search_from, fast_end, end) {
            return Some(start + 1..closer);
        }

        let closer = if fast_end == end {
            None
        } else {
            let mut shared = state.shared_ext();
            let index = shared.get_or_insert_with(|| CloserIndex::new(src));
            index.next_closer(src, fast_end, end)
        };

        if let Some(closer) = closer {
            Some(start + 1..closer)
        } else {
            NoCloserCache::record(state, search_from, end);
            None
        }
    }

    #[derive(Debug, Clone, Copy)]
    struct NoCloserCache {
        from: usize,
        end: usize,
    }

    impl NoCloserCache {
        fn covers(state: &InlineState<'_>, from: usize, end: usize) -> bool {
            state
                .inline_ext
                .get::<Self>()
                .is_some_and(|cache| cache.end == end && from >= cache.from)
        }

        fn record(state: &mut InlineState<'_>, from: usize, end: usize) {
            let cache = state.inline_ext.get_or_insert_with(|| Self { from, end });
            if cache.end == end {
                cache.from = cache.from.min(from);
            } else {
                *cache = Self { from, end };
            }
        }
    }

    #[derive(Debug)]
    pub(super) struct CloserIndex {
        /// Sorted byte offsets of `$` closers valid against the full inline source.
        closers: Vec<usize>,
    }

    impl CloserIndex {
        pub(super) fn new(src: &str) -> Self {
            let bytes = src.as_bytes();
            let closers = if bytes.len() < 3 {
                Vec::new()
            } else {
                memchr::memchr_iter(b'$', &bytes[2..])
                    .map(|offset| offset + 2)
                    .filter(|&pos| is_valid_closer(src, pos, bytes.len()))
                    .collect()
            };
            Self { closers }
        }

        pub(super) fn next_closer(
            &self,
            src: &str,
            from: usize,
            window_end: usize,
        ) -> Option<usize> {
            let idx = self.closers.partition_point(|&pos| pos < from);
            if let Some(&pos) = self.closers.get(idx)
                && pos < window_end
            {
                return Some(pos);
            }
            // A `$` at the exact end of a truncated child window (`window_end < src.len()`)
            // can be excluded from `self.closers` only because `src[window_end]` is an
            // ASCII digit; inside this window there is no byte after it.
            if window_end < src.len() && window_end > from {
                let last = window_end - 1;
                if is_valid_closer(src, last, window_end) {
                    return Some(last);
                }
            }
            None
        }
    }

    fn is_valid_closer(src: &str, pos: usize, window_end: usize) -> bool {
        let bytes = src.as_bytes();
        bytes[pos] == b'$'
            && bytes[pos - 1] != b'\\'
            && !src[..pos].ends_with(char::is_whitespace)
            && (pos + 1 >= window_end || !bytes[pos + 1].is_ascii_digit())
    }

    fn find_valid_closer(
        src: &str,
        from: usize,
        scan_end: usize,
        window_end: usize,
    ) -> Option<usize> {
        let bytes = src.as_bytes();
        let mut search = from;
        while let Some(offset) = memchr::memchr(b'$', &bytes[search..scan_end]) {
            let pos = search + offset;
            if is_valid_closer(src, pos, window_end) {
                return Some(pos);
            }
            search = pos + 1;
        }
        None
    }
}

// --- renderer ---

struct MathRenderer {
    block: bool,
    text: bool,
}

impl MathRenderer {
    fn write_tex_html(&self, tex: &str, output: &mut Writer) {
        #[cfg(not(feature = "katex"))]
        write_html_text(output, tex);
        #[cfg(feature = "katex")]
        {
            static KATEX_CONTEXT: std::sync::LazyLock<katex::KatexContext> =
                std::sync::LazyLock::new(katex::KatexContext::default);
            let setting = katex::Settings::builder().display_mode(self.block).build();
            match katex::render_to_string(&KATEX_CONTEXT, tex, &setting) {
                Ok(html) => output.write_str(&html),
                Err(_) => write_html_text(output, tex),
            }
        }
    }
}

impl<T: NodeValue + AsRef<str>> NodeRenderer<T> for MathRenderer {
    fn render(&self, node: &Node, value: &T, context: &mut RenderContext<'_>, output: &mut Writer) {
        if self.block {
            context.cr(output);
        }
        if self.text {
            output.write_str(value.as_ref());
        } else {
            let (tag, class) = if self.block {
                ("div", "math-block")
            } else {
                ("span", "math-inline")
            };
            let mut attrs = node.attrs().clone();
            attrs.push(("class".into(), class.into()));
            write_html_open(output, tag, &attrs);
            self.write_tex_html(value.as_ref(), output);
            write_html_close(output, tag);
        }
        if self.block {
            context.cr(output);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use regex::Regex;

    use crate as markdown_it;

    // Normalize non-deterministic attribute/style ordering emitted by KaTeX.
    fn normalize_katex_attrs(html: &str) -> String {
        static STYLE_RE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"style="([^"]+)""#).unwrap());
        static MATH_RE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"<math ([^>]+)>"#).unwrap());

        let html = STYLE_RE
            .replace_all(html, |caps: &regex::Captures<'_>| {
                let mut styles: Vec<&str> = caps[1]
                    .split(';')
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .collect();
                styles.sort();
                format!(r#"style="{}""#, styles.join("; ") + ";")
            })
            .into_owned();

        MATH_RE
            .replace_all(&html, |caps: &regex::Captures<'_>| {
                let mut attrs: Vec<&str> = caps[1].split_whitespace().collect();
                attrs.sort();
                format!("<math {}>", attrs.join(" "))
            })
            .into_owned()
    }

    fn run(input: &str, output: &str) {
        let output = if output.is_empty() {
            "".to_owned()
        } else {
            output.to_owned() + "\n"
        };

        let md = &mut markdown_it::MarkdownIt::empty();
        markdown_it::plugins::cmark::add(md);
        markdown_it::plugins::html::add(md);
        markdown_it::plugins::extra::math::add(md);

        let node = md.parse(&(input.to_owned() + "\n"));
        #[cfg(feature = "sourcemap")]
        for node in node.subtree(node.root()) {
            assert!(node.srcmap().is_some());
        }

        let actual = normalize_katex_attrs(&md.render_document(&node, "html"));
        let expected = normalize_katex_attrs(&output);
        assert_eq!(actual, expected);

        let _ = md.parse(input.trim_end());
    }

    #[test]
    #[cfg(not(feature = "katex"))]
    fn math_block_multiline() {
        let input = r#"$$
E=mc^2
$$"#;

        let output = r#"<div class="math-block">E=mc^2</div>"#;

        run(input, output);
    }

    #[test]
    #[cfg(feature = "katex")]
    fn math_block_multiline() {
        let input = r#"$$
E=mc^2
$$"#;

        let output = r#"<div class="math-block"><span class="katex-display"><span class="katex"><span class="katex-mathml"><math xmlns="http://www.w3.org/1998/Math/MathML" display="block"><semantics><mrow><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></mrow><annotation encoding="application/x-tex">E=mc^2</annotation></semantics></math></span><span class="katex-html" aria-hidden="true"><span class="katex-base"><span class="katex-strut" style="height:0.6833em;"></span><span class="mord mathnormal" style="margin-right:0.0576em;">E</span><span class="mspace" style="margin-right:0.2778em;"></span><span class="mrel">=</span><span class="mspace" style="margin-right:0.2778em;"></span></span><span class="katex-base"><span class="katex-strut" style="height:0.8641em;"></span><span class="mord mathnormal">m</span><span class="mord"><span class="mord mathnormal">c</span><span class="msupsub"><span class="vlist-t"><span class="vlist-r"><span class="vlist" style="height:0.8641em;"><span style="margin-right:0.05em; top:-3.113em;"><span class="pstrut" style="height:2.7em;"></span><span class="katex-sizing reset-size6 size3 mtight"><span class="mord mtight">2</span></span></span></span></span></span></span></span></span></span></span></span></div>"#;

        run(input, output);
    }

    #[test]
    #[cfg(not(feature = "katex"))]
    fn math_block_with_empty_line() {
        let input = r#"$$

E=mc^2


$$"#;

        let output = r#"<div class="math-block">E=mc^2</div>"#;

        run(input, output);
    }

    #[test]
    #[cfg(feature = "katex")]
    fn math_block_with_empty_line() {
        let input = r#"$$

E=mc^2


$$"#;

        let output = r#"<div class="math-block"><span class="katex-display"><span class="katex"><span class="katex-mathml"><math xmlns="http://www.w3.org/1998/Math/MathML" display="block"><semantics><mrow><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></mrow><annotation encoding="application/x-tex">E=mc^2</annotation></semantics></math></span><span class="katex-html" aria-hidden="true"><span class="katex-base"><span class="katex-strut" style="height:0.6833em;"></span><span class="mord mathnormal" style="margin-right:0.0576em;">E</span><span class="mspace" style="margin-right:0.2778em;"></span><span class="mrel">=</span><span class="mspace" style="margin-right:0.2778em;"></span></span><span class="katex-base"><span class="katex-strut" style="height:0.8641em;"></span><span class="mord mathnormal">m</span><span class="mord"><span class="mord mathnormal">c</span><span class="msupsub"><span class="vlist-t"><span class="vlist-r"><span class="vlist" style="height:0.8641em;"><span style="margin-right:0.05em; top:-3.113em;"><span class="pstrut" style="height:2.7em;"></span><span class="katex-sizing reset-size6 size3 mtight"><span class="mord mtight">2</span></span></span></span></span></span></span></span></span></span></span></span></div>"#;

        run(input, output);
    }

    #[test]
    #[cfg(not(feature = "katex"))]
    fn math_inline() {
        let input = r#"$E=mc^2$"#;

        let output = r#"<p><span class="math-inline">E=mc^2</span></p>"#;

        run(input, output);
    }

    #[test]
    #[cfg(feature = "katex")]
    fn math_inline() {
        let input = r#"$E=mc^2$"#;

        let output = r#"<p><span class="math-inline"><span class="katex"><span class="katex-mathml"><math xmlns="http://www.w3.org/1998/Math/MathML"><semantics><mrow><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></mrow><annotation encoding="application/x-tex">E=mc^2</annotation></semantics></math></span><span class="katex-html" aria-hidden="true"><span class="katex-base"><span class="katex-strut" style="height:0.6833em;"></span><span class="mord mathnormal" style="margin-right:0.0576em;">E</span><span class="mspace" style="margin-right:0.2778em;"></span><span class="mrel">=</span><span class="mspace" style="margin-right:0.2778em;"></span></span><span class="katex-base"><span class="katex-strut" style="height:0.8141em;"></span><span class="mord mathnormal">m</span><span class="mord"><span class="mord mathnormal">c</span><span class="msupsub"><span class="vlist-t"><span class="vlist-r"><span class="vlist" style="height:0.8141em;"><span style="margin-right:0.05em; top:-3.063em;"><span class="pstrut" style="height:2.7em;"></span><span class="katex-sizing reset-size6 size3 mtight"><span class="mord mtight">2</span></span></span></span></span></span></span></span></span></span></span></span></p>"#;

        run(input, output);
    }

    #[test]
    #[cfg(not(feature = "katex"))]
    fn math_inline_mixed() {
        let input = r#"something$E=mc^2$something"#;

        let output = r#"<p>something<span class="math-inline">E=mc^2</span>something</p>"#;

        run(input, output);
    }

    #[test]
    #[cfg(feature = "katex")]
    fn math_inline_mixed() {
        let input = r#"something$E=mc^2$something"#;

        let output = r#"<p>something<span class="math-inline"><span class="katex"><span class="katex-mathml"><math xmlns="http://www.w3.org/1998/Math/MathML"><semantics><mrow><mi>E</mi><mo>=</mo><mi>m</mi><msup><mi>c</mi><mn>2</mn></msup></mrow><annotation encoding="application/x-tex">E=mc^2</annotation></semantics></math></span><span class="katex-html" aria-hidden="true"><span class="katex-base"><span class="katex-strut" style="height:0.6833em;"></span><span class="mord mathnormal" style="margin-right:0.0576em;">E</span><span class="mspace" style="margin-right:0.2778em;"></span><span class="mrel">=</span><span class="mspace" style="margin-right:0.2778em;"></span></span><span class="katex-base"><span class="katex-strut" style="height:0.8141em;"></span><span class="mord mathnormal">m</span><span class="mord"><span class="mord mathnormal">c</span><span class="msupsub"><span class="vlist-t"><span class="vlist-r"><span class="vlist" style="height:0.8141em;"><span style="margin-right:0.05em;top:-3.063em;"><span class="pstrut" style="height:2.7em;"></span><span class="katex-sizing reset-size6 size3 mtight"><span class="mord mtight">2</span></span></span></span></span></span></span></span></span></span></span></span>something</p>"#;

        run(input, output);
    }

    #[test]
    fn math_inline_with_spaces_not_allowed() {
        let input = r#"$ E=mc^2 $"#;
        let output = r#"<p>$ E=mc^2 $</p>"#;
        run(input, output);

        let input = r#"$E=mc^2 $"#;
        let output = r#"<p>$E=mc^2 $</p>"#;
        run(input, output);

        let input = r#"$ E=mc^2$"#;
        let output = r#"<p>$ E=mc^2$</p>"#;
        run(input, output);
    }

    #[test]
    fn math_inline_with_digit_after_closing() {
        let input = r#"$10 to $20"#;
        let output = r#"<p>$10 to $20</p>"#;
        run(input, output);

        let input = r#"$E=mc^2$1"#;
        let output = r#"<p>$E=mc^2$1</p>"#;
        run(input, output);
    }

    #[test]
    #[cfg(not(feature = "katex"))]
    fn math_inline_long_spans_and_cache_boundaries() {
        let body = "a".repeat(super::inline_scan::FAST_SCAN_BYTES + 32);
        let input = format!("${body}$ and ${body}$1 and ${body}$");
        let output = format!(
            r#"<p><span class="math-inline">{body}</span> and <span class="math-inline">{body}$1 and ${body}</span></p>"#
        );
        run(&input, &output);
    }

    #[test]
    fn math_inline_closer_index_handles_truncated_window_before_digit() {
        let body = "a".repeat(super::inline_scan::FAST_SCAN_BYTES + 16);
        let full = format!("${body}$1");
        let index = super::inline_scan::CloserIndex::new(&full);
        assert_eq!(index.next_closer(&full, 2, full.len()), None);
        assert_eq!(
            index.next_closer(&full, 2, full.len() - 1),
            Some(full.len() - 2)
        );
    }

    #[test]
    fn math_inline_subrange_closing_before_digit_reuses_shared_index() {
        use crate::document::NodeId;
        use crate::parser::inline::{InlineRule, InlineState};
        use crate::render::TransparentRenderer;

        #[derive(Debug)]
        struct DigitClosedContainer;

        struct DigitClosedRule;
        impl InlineRule for DigitClosedRule {
            const MARKER: char = '@';
            const NAMES: &'static [&'static str] = &["digit_closed_test"];

            fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
                assert!(
                    state
                        .shared_ext()
                        .contains::<super::inline_scan::CloserIndex>(),
                    "root scan should populate the shared CloserIndex before entering the subrange"
                );
                let remaining = state.remaining();
                let close = remaining.strip_prefix('@')?.find('1')? + 1;
                let children = state.parse_subrange(1..close)?;
                let node = state.document.create_node(DigitClosedContainer);
                for child in children {
                    state.document.push_child(node, child);
                }
                Some((Some(node), close + 1))
            }
        }

        let mut md = markdown_it::MarkdownIt::empty();
        markdown_it::plugins::cmark::add(&mut md);
        super::add(&mut md);
        md.inline.add_rule::<DigitClosedRule>();
        md.add_renderer::<DigitClosedContainer, _>("html", TransparentRenderer);

        let prefix = "b".repeat(super::inline_scan::FAST_SCAN_BYTES + 16);
        let body = "a".repeat(super::inline_scan::FAST_SCAN_BYTES + 16);
        // Root `$x ...` fails past the fast scan and caches an empty shared
        // `CloserIndex` (the inner opener is preceded by whitespace and the
        // closer is followed by `'1'`). The child subrange ends right before
        // `'1'`, so the reused index must still match `${body}$`.
        let input = format!("$x {prefix}@ ${body}$1");
        let doc = md.parse(&input);

        let math_nodes: Vec<&str> = doc
            .subtree(doc.root())
            .filter_map(|node| node.cast::<super::MathInline>().map(AsRef::as_ref))
            .collect();
        assert_eq!(math_nodes, vec![body.as_str()]);

        #[cfg(not(feature = "katex"))]
        assert_eq!(
            md.render_document(&doc, "html"),
            format!(r#"<p>$x {prefix} <span class="math-inline">{body}</span></p>"#) + "\n",
        );
    }
}
