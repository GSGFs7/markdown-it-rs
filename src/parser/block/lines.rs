use memchr::{memchr_iter, memchr2_iter};

/// Compact per-line offsets and indentation metadata (24 B).
///
/// Sources longer than `u32::MAX` bytes are rejected upfront in
/// [`build_line_offsets`]. `content_indent` (upper 30 bits) and `tab_offset`
/// (lower 2 bits, `0..=3`, since tab expansion only depends on column modulo 4)
/// are packed into a single `u32`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LineOffset {
    /// `line_start` is the actual start of the line.
    ///
    ///     # const IGNORE : &str = stringify! {
    ///     "  >  blockquote\r\n"
    ///      ^-- it will always point here (must not be modified by rules)
    ///     # };
    line_start: u32,

    /// `line_end` is first newline character after the line,
    /// or position after string length if there aren't any newlines left.
    ///
    ///     # const IGNORE : &str = stringify! {
    ///     "  >  blockquote\r\n"
    ///                     ^-- it will point here
    ///     # };
    line_end: u32,

    /// `first_nonspace` is the byte offset of the first non-space character in
    /// the current line.
    ///
    ///     # const IGNORE : &str = stringify! {
    ///     "   >  blockquote\r\n"
    ///            ^-- it will point here when paragraph is parsed
    ///         ^----- it is initially pointed here
    ///     # };
    ///
    /// It will be modified by rules (list and blockquote), chars before it
    /// must be treated as whitespaces.
    ///
    first_nonspace: u32,

    /// Byte offset of the line content after container markers (`bMarks`).
    content_start: u32,

    /// Virtual spaces of `first_nonspace` after tab expansion; `-1` marks a
    /// paragraph-continuation-only line in blockquotes.
    pub(crate) indent_nonspace: i32,

    /// Bits `2..32`: `content_indent`; bits `0..2`: `tab_offset` (mod 4).
    indent_and_tab: u32,
}

impl LineOffset {
    /// Sentinel in the upper 30 bits of `indent_and_tab` indicating that this
    /// line's `content_indent` exceeded [`Self::MAX_INLINE_CONTENT_INDENT`] and
    /// is stored in `BlockState`'s overflow table.
    const CONTENT_INDENT_OVERFLOW: u32 = (1 << 30) - 1;

    pub(crate) const MAX_INLINE_CONTENT_INDENT: usize =
        (Self::CONTENT_INDENT_OVERFLOW - 1) as usize;

    #[inline]
    pub(crate) fn line_start(&self) -> usize {
        self.line_start as usize
    }

    #[inline]
    pub(crate) fn line_end(&self) -> usize {
        self.line_end as usize
    }

    #[inline]
    pub(crate) fn first_nonspace(&self) -> usize {
        self.first_nonspace as usize
    }

    #[inline]
    pub(crate) fn set_first_nonspace(&mut self, value: usize) {
        debug_assert!(u32::try_from(value).is_ok());
        self.first_nonspace = value as u32;
    }

    #[inline]
    pub(crate) fn content_start(&self) -> usize {
        self.content_start as usize
    }

    #[inline]
    pub(crate) fn set_content_start(&mut self, value: usize) {
        debug_assert!(u32::try_from(value).is_ok());
        self.content_start = value as u32;
    }

    /// Returns the inline `content_indent`, or `None` if it overflowed into
    /// `BlockState`'s cold overflow table.
    #[inline]
    pub(crate) fn inline_content_indent(&self) -> Option<usize> {
        let raw = self.indent_and_tab >> 2;
        (raw != Self::CONTENT_INDENT_OVERFLOW).then_some(raw as usize)
    }

    /// Stores `value` inline when it fits in 30 bits (excluding the sentinel)
    /// and returns `true`; otherwise stores the overflow sentinel and returns
    /// `false` so the caller records `value` out-of-line.
    #[inline]
    pub(crate) fn set_content_indent_inline(&mut self, value: usize) -> bool {
        if value <= Self::MAX_INLINE_CONTENT_INDENT {
            self.indent_and_tab = ((value as u32) << 2) | (self.indent_and_tab & 0b11);
            true
        } else {
            self.indent_and_tab =
                (Self::CONTENT_INDENT_OVERFLOW << 2) | (self.indent_and_tab & 0b11);
            false
        }
    }

    #[inline]
    pub(crate) fn tab_offset(&self) -> i32 {
        (self.indent_and_tab & 0b11) as i32
    }

    #[inline]
    pub(crate) fn set_tab_offset(&mut self, value: i32) {
        self.indent_and_tab = (self.indent_and_tab & !0b11) | (value.rem_euclid(4) as u32);
    }
}

pub(crate) fn build_line_offsets(src: &str) -> Vec<LineOffset> {
    let bytes = src.as_bytes();
    // if you really need it bigger. you can patch here to usize/u64
    assert!(
        u32::try_from(bytes.len()).is_ok(),
        "markdown source exceeds 4 GiB limit"
    );

    let mut iter = memchr2_iter(b'\n', b'\r', bytes);
    let Some(first_end) = iter.next() else {
        // Single-line input without line breaks: one scan total.
        return vec![build_line_offset(bytes, 0, bytes.len())];
    };

    let mut line_start = first_end + 1;
    let is_cr_only = bytes[first_end] == b'\r' && bytes.get(line_start) != Some(&b'\n');
    if bytes[first_end] == b'\r' && !is_cr_only {
        line_start += 1;
    }

    if line_start == bytes.len() {
        // Single-line input terminated by one line break: one scan total.
        return vec![build_line_offset(bytes, 0, first_end)];
    }

    // Exact capacity for LF, CRLF, pure-CR, and leading-CR + LF/CRLF inputs
    // without rescanning the first line.
    let tail = &bytes[line_start..];
    let tail_breaks = if is_cr_only {
        memchr_iter(b'\r', tail)
            .count()
            .max(memchr_iter(b'\n', tail).count())
    } else {
        memchr_iter(b'\n', tail).count()
    };
    let has_trailing_break = matches!(bytes[bytes.len() - 1], b'\n' | b'\r');
    let mut result = Vec::with_capacity(tail_breaks + 1 + usize::from(!has_trailing_break));
    result.push(build_line_offset(bytes, 0, first_end));

    for line_end in iter {
        // the LF half of CRLF was already consumed when CR was visited.
        if line_end < line_start {
            continue;
        }

        result.push(build_line_offset(bytes, line_start, line_end));
        line_start = line_end + 1;
        if bytes[line_end] == b'\r' && bytes.get(line_start) == Some(&b'\n') {
            line_start += 1;
        }
    }

    // A final line break ends the preceding line without adding an empty one.
    if line_start < bytes.len() {
        let offset = build_line_offset(bytes, line_start, bytes.len());

        // A trailing whitespace-only segment is indentation of a line that
        // never starts, so it is dropped.
        if offset.first_nonspace < offset.line_end {
            result.push(offset);
        }
    }

    result
}

#[inline]
fn build_line_offset(bytes: &[u8], line_start: usize, line_end: usize) -> LineOffset {
    let mut first_nonspace = line_start;
    let mut indent_nonspace = 0i32;
    while first_nonspace < line_end {
        let width = match bytes[first_nonspace] {
            b' ' => 1,
            b'\t' => 4 - indent_nonspace % 4,
            _ => break,
        };
        indent_nonspace = indent_nonspace
            .checked_add(width)
            .expect("markdown line indentation exceeds i32::MAX columns");
        first_nonspace += 1;
    }

    LineOffset {
        line_start: line_start as u32,
        line_end: line_end as u32,
        first_nonspace: first_nonspace as u32,
        content_start: line_start as u32,
        indent_nonspace,
        indent_and_tab: 0,
    }
}

/// Calculate spaces and tab-expanded indent starting at `pos` from the given
/// virtual `column` (needed after container markers, which shift tab stops).
///
/// Returns `(relative_indent, first_nonspace_byte_offset)`.
pub(crate) fn find_indent_of_from_column(
    line: &str,
    mut pos: usize,
    mut column: usize,
) -> (usize, usize) {
    let bytes = line.as_bytes();
    let mut indent = 0;

    while pos < bytes.len() {
        match bytes[pos] {
            b' ' => {
                indent += 1;
                column += 1;
                pos += 1;
            }
            b'\t' => {
                let width = 4 - column % 4;
                indent += width;
                column += width;
                pos += 1;
            }
            _ => break,
        }
    }

    (indent, pos)
}

#[cfg(test)]
mod tests {
    use super::{LineOffset, build_line_offsets, find_indent_of_from_column};

    fn compact(offsets: &[LineOffset]) -> Vec<(usize, usize, usize, i32)> {
        offsets
            .iter()
            .map(|line| {
                (
                    line.line_start(),
                    line.line_end(),
                    line.first_nonspace(),
                    line.indent_nonspace,
                )
            })
            .collect()
    }

    #[test]
    fn line_offset_stays_compact() {
        assert_eq!(std::mem::size_of::<LineOffset>(), 24);
    }

    #[test]
    fn content_indent_and_tab_offset_pack_independently() {
        let mut line = build_line_offsets("hello")[0];
        for indent in [0, 1, 4, 1024, LineOffset::MAX_INLINE_CONTENT_INDENT] {
            for tab in [-5, -1, 0, 1, 2, 3, 7, 100] {
                assert!(line.set_content_indent_inline(indent));
                line.set_tab_offset(tab);
                assert_eq!(line.inline_content_indent(), Some(indent));
                assert_eq!(line.tab_offset(), tab.rem_euclid(4));
                assert!(line.set_content_indent_inline(indent));
                assert_eq!(line.tab_offset(), tab.rem_euclid(4));
            }
        }

        assert!(!line.set_content_indent_inline(1 << 30));
        assert_eq!(line.inline_content_indent(), None);
        line.set_tab_offset(3);
        assert_eq!(line.inline_content_indent(), None);
        assert_eq!(line.tab_offset(), 3);
    }

    #[test]
    fn empty_input_has_one_empty_line() {
        assert_eq!(compact(&build_line_offsets("")), vec![(0, 0, 0, 0)]);
    }

    #[test]
    fn supports_lf_crlf_and_cr_line_endings() {
        assert_eq!(
            compact(&build_line_offsets("a\nb")),
            vec![(0, 1, 0, 0), (2, 3, 2, 0)]
        );
        assert_eq!(
            compact(&build_line_offsets("a\r\nb")),
            vec![(0, 1, 0, 0), (3, 4, 3, 0)]
        );
        assert_eq!(
            compact(&build_line_offsets("a\rb")),
            vec![(0, 1, 0, 0), (2, 3, 2, 0)]
        );
        // Single-line and multi-line inputs pre-allocate exact capacity for
        // single-line, LF, CRLF, and pure-CR endings.
        for (input, expected_len) in [
            ("single-line", 1),
            ("single-lf\n", 1),
            ("single-crlf\r\n", 1),
            ("single-cr\r", 1),
            ("a\nb\nc", 3),
            ("a\nb\nc\n", 3),
            ("a\r\nb\r\nc\r\n", 3),
            ("a\rb\rc", 3),
            ("a\rb\rc\r", 3),
        ] {
            let offsets = build_line_offsets(input);
            assert_eq!(offsets.len(), expected_len, "len for {input:?}");
            assert_eq!(offsets.capacity(), expected_len, "cap for {input:?}");
        }

        // Leading standalone CR followed by LF-delimited lines should still
        // pre-allocate exact capacity without repeated Vec growth.
        let mixed = format!("\r{}", "a\n".repeat(4096));
        let offsets = build_line_offsets(&mixed);
        assert_eq!(offsets.len(), 4097);
        assert_eq!(offsets.capacity(), 4097);
    }

    #[test]
    fn final_line_break_does_not_add_an_empty_line() {
        assert_eq!(compact(&build_line_offsets("a\n")), vec![(0, 1, 0, 0)]);
        assert_eq!(
            compact(&build_line_offsets("\n\n")),
            vec![(0, 0, 0, 0), (1, 1, 1, 0)]
        );
    }

    #[test]
    fn drops_trailing_whitespace_only_segment() {
        assert_eq!(
            compact(&build_line_offsets("<style\n  ")),
            vec![(0, 6, 0, 0)]
        );
        assert_eq!(compact(&build_line_offsets("a\n\t")), vec![(0, 1, 0, 0)]);
        // Whitespace-only tail after content is dropped; alone it keeps one line.
        assert_eq!(compact(&build_line_offsets("   ")), vec![(0, 3, 3, 3)]);
        assert_eq!(compact(&build_line_offsets("  \n  ")), vec![(0, 2, 2, 2)]);
        // Interior whitespace-only lines are preserved.
        assert_eq!(
            compact(&build_line_offsets("a\n  \nb")),
            vec![(0, 1, 0, 0), (2, 4, 4, 2), (5, 6, 5, 0)]
        );
    }

    #[test]
    fn expands_only_leading_spaces_and_tabs() {
        assert_eq!(
            compact(&build_line_offsets(" \t foo\n\t \tbar")),
            vec![(0, 6, 3, 5), (7, 13, 10, 8)]
        );
    }

    #[test]
    fn offsets_remain_on_utf8_boundaries() {
        assert_eq!(
            compact(&build_line_offsets("中\n é")),
            vec![(0, 3, 0, 0), (4, 7, 5, 1)]
        );
    }

    #[test]
    fn handles_deep_indentation() {
        let src = "                \titem";
        assert_eq!(
            compact(&build_line_offsets(src)),
            vec![(0, src.len(), 17, 20)]
        );
    }

    #[test]
    fn finds_indent_from_virtual_column() {
        assert_eq!(find_indent_of_from_column(">\tfoo", 1, 1), (3, 2));
        assert_eq!(find_indent_of_from_column("> \tfoo", 1, 1), (3, 3));
        assert_eq!(find_indent_of_from_column("1.\t\tfoo", 2, 2), (6, 4));
        assert_eq!(find_indent_of_from_column("foo", 0, 0), (0, 0));
    }
}
