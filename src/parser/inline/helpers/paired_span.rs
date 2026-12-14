//! Internal boundary scanner for custom paired syntax such as `{{value}}` or
//! `[[text]]`.
//!
//! Public configuration and match types ([`PairOptions`], [`EscapePolicy`],
//! [`NestingPolicy`], [`PairMatch`]) are re-exported from [`crate::plugin`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use crate::parser::inline::InlineState;
use crate::parser::inline::state::ScanLimitCache;

/// Backslash escape policy for [`PairOptions::escape`].
///
/// Controls whether preceding backslashes prevent a marker inside the body from
/// opening a nested span or closing the current span. Backslashes are preserved
/// verbatim in the matched body.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EscapePolicy {
    /// Backslashes are literal and never escape markers.
    #[default]
    None,
    /// A marker preceded by an odd run of backslashes is treated as literal.
    ///
    /// Backslashes remain in the body; markers consume atomically, so trailing
    /// backslashes inside a marker never escape the following body byte.
    Backslash,
}

/// Nesting policy for [`PairOptions::nesting`].
///
/// Controls whether matching openers inside the body must be balanced before a
/// closer ends the span.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NestingPolicy {
    /// The first unescaped closer ends the span without balancing openers.
    #[default]
    None,
    /// Balance nested occurrences of the same opening and closing markers.
    ///
    /// Requires non-overlapping markers (neither marker may be a prefix of the
    /// other).
    SamePair,
}

/// Boundary-scanning options for custom paired inline syntax such as `{{value}}`
/// or `[[text]]`.
///
/// Pass to [`InlinePluginState::scan_pair`](crate::plugin::InlinePluginState::scan_pair) /
/// [`consume_pair`](crate::plugin::InlinePluginState::consume_pair) for literal
/// inline leaves, or to
/// [`InlineContainerState::consume_part`](crate::plugin::InlineContainerState::consume_part)
/// for containers whose body is parsed as Markdown children (skipping matched
/// inline constructs such as code spans).
///
/// Defaults: [`EscapePolicy::None`], [`NestingPolicy::None`], empty bodies
/// allowed, line breaks forbidden.
///
/// ```rust
/// use markdown_it::MarkdownIt;
/// use markdown_it::plugin::{EscapePolicy, PairOptions, PluginSpec};
///
/// #[derive(Debug)]
/// struct Variable(String);
///
/// let options = PairOptions::new("{{", "}}").escape(EscapePolicy::Backslash);
/// let plugin = PluginSpec::new("variable")
///     .inline_leaf::<Variable>()
///     .marker('{')
///     .parse(move |cx| {
///         let matched = cx.scan_pair(&options)?;
///         let value = Variable(cx.remaining_slice(matched.body)?.to_owned());
///         cx.advance_bytes(matched.consumed).then_some(value)
///     })
///     .render_html(|value, html| { html.element("code").text(&value.0); })
///     .finish();
/// let md = MarkdownIt::builder().plugin(plugin).build();
/// assert_eq!(md.render("{{*something*}}"), "<p><code>*something*</code></p>\n");
/// ```
///
/// See [`InlineContainerBuilder::parse`](crate::plugin::InlineContainerBuilder::parse)
/// for a parsed-container example.
#[derive(Debug, Clone, Copy)]
pub struct PairOptions<'a> {
    open: &'a str,
    close: &'a str,
    escape: EscapePolicy,
    nesting: NestingPolicy,
    allow_empty: bool,
    allow_line_breaks: bool,
}

impl<'a> PairOptions<'a> {
    /// Use `open` and `close` as markers.
    /// Equal markers are allowed unless [`NestingPolicy::SamePair`] is used.
    ///
    /// # Panics
    ///
    /// Panics if either marker is empty.
    pub fn new(open: &'a str, close: &'a str) -> Self {
        assert!(!open.is_empty(), "paired_span opener must not be empty");
        assert!(!close.is_empty(), "paired_span closer must not be empty");
        Self {
            open,
            close,
            escape: EscapePolicy::None,
            nesting: NestingPolicy::None,
            allow_empty: true,
            allow_line_breaks: false,
        }
    }

    /// Set backslash handling.
    ///
    /// Use this when a marker may be escaped, such as `\}}` not closing the span.
    pub fn escape(mut self, escape: EscapePolicy) -> Self {
        self.escape = escape;
        self
    }

    /// Balance nested occurrences of this pair.
    ///
    /// Use this when the same pair may nest, such as `{{a{{b}}c}}`.
    ///
    /// # Panics
    ///
    /// With [`NestingPolicy::SamePair`], panics if one marker is a prefix of the other
    /// (including equal markers), because recognition would be ambiguous.
    pub fn nesting(mut self, nesting: NestingPolicy) -> Self {
        if nesting == NestingPolicy::SamePair {
            assert!(
                !self.open.starts_with(self.close) && !self.close.starts_with(self.open),
                "nested paired_span markers must not be prefixes of each other"
            );
        }

        self.nesting = nesting;
        self
    }

    /// Allow an empty body. Whitespace-only bodies count as non-empty.
    ///
    /// Use `false` when `{{}}` should not form a span.
    pub fn allow_empty(mut self, allow: bool) -> Self {
        self.allow_empty = allow;
        self
    }

    /// Allow `\r` and `\n` anywhere in the span, including its markers.
    ///
    /// Use `true` when the body or markers may span lines. The default keeps the
    /// whole span on one line.
    pub fn allow_line_breaks(mut self, allow: bool) -> Self {
        self.allow_line_breaks = allow;
        self
    }
}

/// Byte offsets returned by scanning a [`PairOptions`] span.
///
/// Both `body` and `consumed` are UTF-8 byte offsets relative to the
/// `remaining()` slice at the time of the scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairMatch {
    /// Body between the outer markers, verbatim (whitespace and escapes included).
    pub body: Range<usize>,
    /// Total bytes consumed, including the outer markers. Always nonzero.
    pub consumed: usize,
}

/// Scan a pair starting at the first byte of `src`.
///
/// Returns `None` if the opener is missing, the pair is unclosed, a line break
/// is forbidden, or an empty body is forbidden. The opening marker is matched
/// literally; if escapes should apply to it, the caller must check beforehand.
pub(crate) fn scan(src: &str, options: &PairOptions<'_>) -> Option<PairMatch> {
    let newline_forbidden = !options.allow_line_breaks;
    if !src.starts_with(options.open) || (newline_forbidden && options.open.contains(['\r', '\n']))
    {
        return None;
    }

    let escaping = options.escape == EscapePolicy::Backslash;
    let nesting = options.nesting == NestingPolicy::SamePair;
    let body_start = options.open.len();
    let mut pos = body_start;
    let mut depth = 1usize;
    let mut odd_backslashes = false;
    while let Some(ch) = src[pos..].chars().next() {
        if newline_forbidden && matches!(ch, '\r' | '\n') {
            return None;
        }

        // A character is escaped when preceded by an odd run of backslashes.
        let is_escaped = escaping && odd_backslashes;
        if !is_escaped {
            let remaining = &src[pos..];
            if remaining.starts_with(options.close) {
                if newline_forbidden && options.close.contains(['\r', '\n']) {
                    return None;
                }

                depth -= 1;
                if depth == 0 {
                    return (options.allow_empty || pos > body_start).then_some(PairMatch {
                        body: body_start..pos,
                        consumed: pos + options.close.len(),
                    });
                }
                pos += options.close.len();
                continue;
            }

            if nesting && remaining.starts_with(options.open) {
                depth += 1;
                pos += options.open.len();
                continue;
            }
        }

        odd_backslashes = escaping && ch == '\\' && !odd_backslashes;
        pos += ch.len_utf8();
    }

    None
}

/// Whether `source` starts with the closer, or with the opener when nesting.
fn starts_pair_marker(source: &str, options: &PairOptions<'_>, nesting: bool) -> bool {
    source.starts_with(options.close) || (nesting && source.starts_with(options.open))
}

#[derive(Debug, Default)]
pub(crate) struct PairScanCache {
    /// Includes escaped and opaque occurrences, so this can overcount closers.
    closers: HashMap<String, Rc<[usize]>>,
    line_breaks: Option<Vec<usize>>,
    failed_suffixes: HashMap<String, HashSet<FailedSuffix>>,
}

/// A non-nesting probe at a token boundary strictly past the start of the pair
/// body, with no pending text or odd backslash.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct FailedSuffix {
    position: usize,
    end: usize,
    depth: u32,
    link_level: i32,
    markdown_link_depth: u32,
    html_link_depth: u32,
    special_scan_disabled: bool,
    escaping: bool,
    newline_forbidden: bool,
}

impl PairScanCache {
    fn cached_closers(&self, close: &str) -> Option<Rc<[usize]>> {
        self.closers.get(close).cloned()
    }

    fn closers(&mut self, source: &str, close: &str) -> Rc<[usize]> {
        if let Some(positions) = self.closers.get(close) {
            return Rc::clone(positions);
        }

        let source_bytes = source.as_bytes();
        let close_bytes = close.as_bytes();
        let mut positions = Vec::new();
        if close_bytes.len() == 1 {
            positions.extend(memchr::memchr_iter(close_bytes[0], source_bytes));
        } else if let Some(&first) = close_bytes.first() {
            let step = close.chars().next().unwrap().len_utf8();
            let mut start = 0;
            while let Some(offset) = memchr::memchr(first, &source_bytes[start..]) {
                let pos = start + offset;
                if source_bytes[pos..].starts_with(close_bytes) {
                    positions.push(pos);
                    // Include overlapping occurrences, also for UTF-8 markers.
                    start = pos + step;
                } else {
                    start = pos + 1;
                }
            }
        }
        let positions: Rc<[usize]> = positions.into();
        self.line_breaks
            .get_or_insert_with(|| memchr::memchr2_iter(b'\r', b'\n', source_bytes).collect());
        self.closers.insert(close.to_owned(), positions.clone());
        positions
    }

    fn line_end(&self, start: usize, end: usize) -> usize {
        let Some(breaks) = &self.line_breaks else {
            return end;
        };
        let first = breaks.partition_point(|&pos| pos < start);
        breaks.get(first).map_or(end, |&pos| pos.min(end))
    }
}

const STACK_RED_ZONE: usize = 64 * 1024;
const STACK_GROW_SIZE: usize = 1024 * 1024;

/// Scan a container pair against the active inline rules without moving the
/// parent cursor. `offset` and the result are relative to the remaining source.
/// Nested container rules are suppressed; nesting follows `PairOptions`. Results
/// depend on the rule set, `max_nesting` and shared caches.
pub(crate) fn scan_inline(
    parent: &mut InlineState<'_>,
    offset: usize,
    options: &PairOptions<'_>,
) -> Option<PairMatch> {
    if !stacker::remaining_stack().is_some_and(|bytes| bytes >= STACK_RED_ZONE) {
        return scan_inline_on_new_stack(parent, offset, options);
    }
    scan_inline_body(parent, offset, options)
}

#[cold]
#[inline(never)]
fn scan_inline_on_new_stack(
    parent: &mut InlineState<'_>,
    offset: usize,
    options: &PairOptions<'_>,
) -> Option<PairMatch> {
    stacker::grow(STACK_GROW_SIZE, || {
        scan_inline_body(parent, offset, options)
    })
}

#[inline(always)]
fn scan_inline_body(
    parent: &mut InlineState<'_>,
    offset: usize,
    options: &PairOptions<'_>,
) -> Option<PairMatch> {
    PairScan::new(parent, offset, options)?.run()
}

struct PairScan<'a, 'o> {
    session: InlineState<'a>,
    /// Body up to the end of the parent window.
    body_source: &'a str,
    options: &'o PairOptions<'o>,
    /// Byte offset of the opening marker.
    origin: usize,
    level: usize,
    odd_backslashes: bool,
    newline_forbidden: bool,
    escaping: bool,
    nesting: bool,
    closers: Option<Rc<[usize]>>,
    closers_end: usize,
    cache: Rc<RefCell<ScanLimitCache>>,
    failure_checkpoints: Vec<FailedSuffix>,
}

impl<'a, 'o> PairScan<'a, 'o> {
    fn new(
        parent: &'a mut InlineState<'_>,
        offset: usize,
        options: &'o PairOptions<'o>,
    ) -> Option<Self> {
        let newline_forbidden = !options.allow_line_breaks;
        let source = parent.remaining().get(offset..)?;
        if !source.starts_with(options.open)
            || (newline_forbidden
                && (options.open.contains(['\r', '\n']) || options.close.contains(['\r', '\n'])))
        {
            return None;
        }

        let origin = parent.pos + offset;
        let cache = Rc::clone(parent.scan_limit_cache());
        let closers = cache.borrow().pair_scan.cached_closers(options.close);
        let mut closers_end = 0;
        if let Some(closers) = &closers {
            let end = if newline_forbidden {
                cache
                    .borrow()
                    .pair_scan
                    .line_end(origin + options.open.len(), parent.pos_max)
            } else {
                parent.pos_max
            };
            closers_end = closers.partition_point(|&pos| pos + options.close.len() <= end);
            if closers_end == 0 || closers[closers_end - 1] < origin + options.open.len() {
                return None;
            }
        }
        let end = parent.remaining().len();
        let child = parent.child_session_at(
            offset + options.open.len()..end,
            parent.depth.saturating_add(1),
            parent.link_level,
        )?;
        let body_source = child.source;
        let mut session = child.state;
        // Re-entering container rules would recurse for every nested opener.
        session.suppress_containers_for_probe();
        // Probe sessions recognize all bracket constructs so they can skip
        // their spans; the parent's link-label scan only owns its own window.
        session.suppress_bracket_links = false;
        Some(Self {
            session,
            body_source,
            options,
            origin,
            level: 1,
            odd_backslashes: false,
            newline_forbidden,
            escaping: options.escape == EscapePolicy::Backslash,
            nesting: options.nesting == NestingPolicy::SamePair,
            closers,
            closers_end,
            cache,
            failure_checkpoints: Vec::new(),
        })
    }

    fn run(mut self) -> Option<PairMatch> {
        while self.session.pos < self.session.pos_max {
            if self.check_failed_suffix() {
                self.record_failure();
                return None;
            }
            let remaining = self.session.remaining();
            let ch = remaining.chars().next()?;
            if self.newline_forbidden && matches!(ch, '\r' | '\n') {
                self.record_failure();
                return None;
            }

            let escaped = self.escaping && self.odd_backslashes;
            if !escaped {
                if remaining.starts_with(self.options.close) {
                    if self.newline_forbidden && self.options.close.contains(['\r', '\n']) {
                        return None;
                    }

                    self.level -= 1;
                    if self.level == 0 {
                        return self.matched();
                    }
                    self.session.advance_probe(self.options.close.len(), true);
                    continue;
                }

                if self.nesting && remaining.starts_with(self.options.open) {
                    // A matched inline construct starting at the opener wins
                    // over nesting: its markers stay opaque, as documented.
                    let before = self.session.pos;
                    if self.session.probe_opaque_token().is_some() {
                        if self.newline_forbidden
                            && self.session.src[before..self.session.pos].contains(['\r', '\n'])
                        {
                            self.record_failure();
                            return None;
                        }
                        continue;
                    }
                    self.level += 1;
                    // Each opener needs a distinct raw closer; reject runs with
                    // too few without scanning the rest of the suffix.
                    if let Some(closers) = &self.closers {
                        let first = closers[..self.closers_end]
                            .partition_point(|&pos| pos < self.session.pos);
                        if self.level > self.closers_end - first {
                            return None;
                        }
                    }
                    self.session.advance_probe(self.options.open.len(), true);
                    continue;
                }
            }

            // Keep pair markers literal after a backslash unless the escape
            // policy owns them; otherwise skip with the escape rule.
            let literal_marker_after_backslash = ch == '\\'
                && !self.escaping
                && starts_pair_marker(&remaining[1..], self.options, self.nesting);
            if escaped
                || literal_marker_after_backslash
                || self.session.depth >= self.session.markdown_it().max_nesting
            {
                self.odd_backslashes = self.escaping && ch == '\\' && !self.odd_backslashes;
                self.session.advance_probe(ch.len_utf8(), true);
                continue;
            }

            let before = self.session.pos;
            let body_offset = before - self.origin - self.options.open.len();
            self.session.probe_token_until(|text| {
                text.char_indices()
                    .skip(1)
                    .find(|&(pos, ch)| {
                        ch == '\\'
                            || (self.newline_forbidden && matches!(ch, '\r' | '\n'))
                            || starts_pair_marker(
                                &self.body_source[body_offset + pos..],
                                self.options,
                                self.nesting,
                            )
                    })
                    .map_or(text.len(), |(pos, _)| pos)
            })?;
            // Without an escape rule, PairOptions still handles marker escaping.
            self.odd_backslashes = self.escaping && ch == '\\' && self.session.pos == before + 1;
            // Opaque constructs may span lines, but the pair still forbids them.
            if self.newline_forbidden
                && self.session.src[before..self.session.pos].contains(['\r', '\n'])
            {
                self.record_failure();
                return None;
            }
        }
        self.record_failure();
        None
    }

    fn check_failed_suffix(&mut self) -> bool {
        // The first long failure builds the raw index. Only collect
        // checkpoints once that index has proved insufficient, and only past
        // the start of the pair body so `prev_char()` matches earlier openers.
        if self.nesting
            || self.closers.is_none()
            || self.odd_backslashes
            || self.session.pos == self.session.pos_min
            || !self.session.trailing_text().is_empty()
        {
            return false;
        }

        let checkpoint = FailedSuffix {
            position: self.session.pos,
            end: self.session.pos_max,
            depth: self.session.depth,
            link_level: self.session.link_level,
            markdown_link_depth: self.session.markdown_link_depth,
            html_link_depth: self.session.html_link_depth,
            special_scan_disabled: self.session.special_scan_disabled(),
            escaping: self.escaping,
            newline_forbidden: self.newline_forbidden,
        };
        if self
            .cache
            .borrow()
            .pair_scan
            .failed_suffixes
            .get(self.options.close)
            .is_some_and(|suffixes| suffixes.contains(&checkpoint))
        {
            return true;
        }
        self.failure_checkpoints.push(checkpoint);
        false
    }

    fn record_failure(&mut self) {
        // Index only after a failed scan long enough to pay for the allocation.
        if self.closers.is_none() && self.session.pos - self.origin >= 64 {
            self.cache
                .borrow_mut()
                .pair_scan
                .closers(&self.session.src, self.options.close);
        }
        if !self.failure_checkpoints.is_empty() {
            self.cache
                .borrow_mut()
                .pair_scan
                .failed_suffixes
                .entry(self.options.close.to_owned())
                .or_default()
                .extend(self.failure_checkpoints.drain(..));
        }
    }

    fn matched(&self) -> Option<PairMatch> {
        let body = self.options.open.len()..self.session.pos - self.origin;
        (self.options.allow_empty || body.start != body.end).then_some(PairMatch {
            body,
            consumed: self.session.pos - self.origin + self.options.close.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closer_index_includes_overlaps_and_is_scoped_to_each_marker() {
        let mut cache = PairScanCache::default();
        let source = "abababa 雪雪雪";
        let first = cache.closers(source, "aba");
        assert_eq!(&*first, &[0, 2, 4]);
        assert_eq!(&*cache.closers(source, "雪雪"), &[8, 11]);
        assert!(cache.closers(source, "missing").is_empty());
        assert!(Rc::ptr_eq(&first, &cache.closers(source, "aba")));
    }

    #[test]
    fn preserves_body_and_reports_byte_offsets() {
        let source = "«🦀 雪 *x* 🦀»tail";
        let matched = scan(source, &PairOptions::new("«🦀", "🦀»")).unwrap();
        assert_eq!(&source[matched.body.clone()], " 雪 *x* ");
        assert_eq!(matched.body.start, "«🦀".len());
        assert_eq!(matched.consumed, source.len() - "tail".len());
        assert!(source.is_char_boundary(matched.body.end));
    }

    #[test]
    fn requires_an_opener_and_a_complete_closer() {
        let options = PairOptions::new("{{", "}}");
        for source in ["", "x{{a}}", "{a}}", "{{", "{{a}", "{{a"] {
            assert_eq!(scan(source, &options), None, "{source:?}");
        }
        let matched = scan("{{a}}}}", &options).unwrap();
        assert_eq!(
            matched,
            PairMatch {
                body: 2..3,
                consumed: 5
            }
        );
    }

    #[test]
    fn empty_and_whitespace_policies() {
        let options = PairOptions::new("{{", "}}");
        assert_eq!(scan("{{}}", &options).unwrap().body, 2..2);
        let options = options.allow_empty(false);
        assert_eq!(scan("{{}} later }}", &options), None);
        assert_eq!(scan("{{ }}", &options).unwrap().body, 2..3);
    }

    #[test]
    fn line_breaks_include_crlf_and_markers() {
        for newline in ["\n", "\r", "\r\n"] {
            let source = format!("{{{{a{newline}b}}}}tail");
            let options = PairOptions::new("{{", "}}");
            assert_eq!(scan(&source, &options), None);
            assert_eq!(
                scan(&source, &options.allow_line_breaks(true))
                    .unwrap()
                    .consumed,
                source.len() - 4
            );
        }
        let options = PairOptions::new("{\n", "\n}");
        assert_eq!(scan("{\nx\n}", &options), None);
        assert!(scan("{\nx\n}", &options.allow_line_breaks(true)).is_some());
        assert_eq!(
            scan("{{a}}\n", &PairOptions::new("{{", "}}"))
                .unwrap()
                .consumed,
            5
        );
    }

    #[test]
    fn backslash_parity_and_literal_preservation() {
        for count in 0..8 {
            let source = format!("{{{{雪{}}}}}tail}}}}", "\\".repeat(count));
            let options = PairOptions::new("{{", "}}").escape(EscapePolicy::Backslash);
            let matched = scan(&source, &options).unwrap();
            let end = if count % 2 == 0 {
                "{{雪".len() + count
            } else {
                source.len() - 2
            };
            assert_eq!(matched.body, 2..end, "{source:?}");
            assert_eq!(matched.consumed, end + 2);
            assert_eq!(
                scan(&source, &options.escape(EscapePolicy::None))
                    .unwrap()
                    .body
                    .end,
                "{{雪".len() + count
            );
        }
        let options = PairOptions::new("{{", "}}").escape(EscapePolicy::Backslash);
        assert_eq!(scan(r"{{x\}}", &options), None);
    }

    #[test]
    fn balances_nested_markers_and_ignores_escaped_openers() {
        let source = "{{a{{b}}c}}tail";
        let options = PairOptions::new("{{", "}}");
        assert_eq!(&source[scan(source, &options).unwrap().body], "a{{b");
        let options = options.nesting(NestingPolicy::SamePair);
        assert_eq!(&source[scan(source, &options).unwrap().body], "a{{b}}c");
        assert_eq!(scan("{{a{{b}}", &options), None);
        let source = r"{{a\{{b}}tail";
        assert_eq!(scan(source, &options), None);
        let matched = scan(source, &options.escape(EscapePolicy::Backslash)).unwrap();
        assert_eq!(&source[matched.body], r"a\{{b");
    }

    #[test]
    fn equal_markers_and_markdown_are_literal() {
        let source = "$$*x*$$tail";
        assert_eq!(
            &source[scan(source, &PairOptions::new("$$", "$$")).unwrap().body],
            "*x*"
        );
        let source = "[[`]]`]]";
        assert_eq!(
            &source[scan(source, &PairOptions::new("[[", "]]")).unwrap().body],
            "`"
        );
    }

    #[test]
    fn deeply_nested_unclosed_input_uses_no_recursion() {
        let source = "{{".repeat(100_000);
        assert_eq!(
            scan(
                &source,
                &PairOptions::new("{{", "}}").nesting(NestingPolicy::SamePair)
            ),
            None
        );
    }

    #[test]
    #[should_panic(expected = "opener must not be empty")]
    fn rejects_empty_opener() {
        PairOptions::new("", "}}");
    }

    #[test]
    #[should_panic(expected = "closer must not be empty")]
    fn rejects_empty_closer() {
        PairOptions::new("{{", "");
    }

    #[test]
    #[should_panic(expected = "must not be prefixes")]
    fn rejects_equal_nested_markers() {
        PairOptions::new("$$", "$$").nesting(NestingPolicy::SamePair);
    }

    #[test]
    #[should_panic(expected = "must not be prefixes")]
    fn rejects_nested_opener_prefix() {
        PairOptions::new("[", "[[").nesting(NestingPolicy::SamePair);
    }

    #[test]
    #[should_panic(expected = "must not be prefixes")]
    fn rejects_nested_closer_prefix() {
        PairOptions::new("[[", "[").nesting(NestingPolicy::SamePair);
    }
}
