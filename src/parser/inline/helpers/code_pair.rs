//! Internal helper for CommonMark-style variable-length literal spans (such as
//! `` `code span` ``).
//!
//! Register a rule with [`add_with`]:
//! - `MARKER` - marker character
//! - `md` - parser instance
//! - `f` - factory creating the container [`NodeId`]
//!
//! Matching follows CommonMark code-span rules: literal runs of `MARKER` whose
//! length differs from the opener stay verbatim inside the body, and one pair
//! of surrounding spaces is trimmed when the body is not all spaces. If two
//! rules register the same marker, only the first matches.
use smallstr::SmallStr;

use crate::MarkdownIt;
use crate::document::{Document, NodeId, Text};
use crate::parser::inline::{InlineRule, InlineState};

#[derive(Debug, Default, Clone)]
struct CodePairCache<const MARKER: char> {
    scanned: bool,
    max: Vec<usize>,
}
#[derive(Debug)]
struct CodePairConfig<const MARKER: char>(fn(&mut Document, usize) -> NodeId);

pub(crate) fn add_with<const MARKER: char>(
    md: &mut MarkdownIt,
    f: fn(&mut Document, length: usize) -> NodeId,
) {
    md.ext.insert(CodePairConfig::<MARKER>(f));

    let builder = md
        .inline
        .add_pair_probe_reusable_rule::<CodePairScanner<MARKER>>();
    if MARKER == '`' {
        builder.alias_named("backticks");
    }
}

pub(crate) struct CodePairScanner<const MARKER: char>;
impl<const MARKER: char> InlineRule for CodePairScanner<MARKER> {
    const MARKER: char = MARKER;
    const NAMES: &'static [&'static str] = &["code_pair"];

    fn check(context: &mut InlineState<'_>) -> Option<usize> {
        let follows_marker = context.trailing_text().ends_with(MARKER);
        let matched = scan_code_pair_bounds::<MARKER>(
            &context.src,
            context.pos,
            context.pos_max,
            follows_marker,
            &mut context.inline_ext,
        );
        matched.map(|matched| matched.consumed)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let matched = scan_code_pair::<MARKER>(
            &state.src,
            state.pos,
            state.pos_max,
            state.trailing_text().ends_with(MARKER),
            &mut state.inline_ext,
        )?;
        let f = state
            .markdown_it()
            .ext
            .get::<CodePairConfig<MARKER>>()
            .unwrap()
            .0;
        let node = f(state.document, matched.marker_len);
        let text = state
            .document
            .create_node(Text::from_small(matched.content));
        #[cfg(feature = "sourcemap")]
        {
            let srcmap = state.get_map(matched.content_start, matched.content_end);
            state.document.node_mut(text).set_srcmap(srcmap);
        }
        state.document.push_child(node, text);
        Some((Some(node), matched.consumed))
    }
}

struct CodePairBounds {
    marker_len: usize,
    consumed: usize,
    content_start: usize,
    content_end: usize,
}

struct CodePairMatch {
    marker_len: usize,
    consumed: usize,
    #[cfg(feature = "sourcemap")]
    content_start: usize,
    #[cfg(feature = "sourcemap")]
    content_end: usize,
    content: SmallStr,
}

fn scan_code_pair<const MARKER: char>(
    src: &str,
    start: usize,
    end: usize,
    follows_marker: bool,
    inline_ext: &mut crate::common::extset::InlineRootExtSet,
) -> Option<CodePairMatch> {
    let bounds = scan_code_pair_bounds::<MARKER>(src, start, end, follows_marker, inline_ext)?;

    #[cfg(feature = "sourcemap")]
    let mut mapped_start = bounds.content_start;
    #[cfg(feature = "sourcemap")]
    let mut mapped_end = bounds.content_end;
    let mut slice = &src[bounds.content_start..bounds.content_end];
    if slice.len() >= 2
        && matches!(slice.as_bytes()[0], b' ' | b'\n')
        && matches!(slice.as_bytes()[slice.len() - 1], b' ' | b'\n')
        && slice.bytes().any(|b| b != b' ' && b != b'\n')
    {
        slice = &slice[1..slice.len() - 1];
        #[cfg(feature = "sourcemap")]
        {
            mapped_start += 1;
            mapped_end -= 1;
        }
    }
    let content = if memchr::memchr(b'\n', slice.as_bytes()).is_some() {
        let mut out = SmallStr::with_capacity(slice.len());
        let mut rest = slice;
        while let Some(pos) = memchr::memchr(b'\n', rest.as_bytes()) {
            out.push_str(&rest[..pos]);
            out.push(' ');
            rest = &rest[pos + 1..];
        }
        out.push_str(rest);
        out
    } else {
        SmallStr::from_str_slice(slice)
    };

    Some(CodePairMatch {
        marker_len: bounds.marker_len,
        consumed: bounds.consumed,
        #[cfg(feature = "sourcemap")]
        content_start: mapped_start,
        #[cfg(feature = "sourcemap")]
        content_end: mapped_end,
        content,
    })
}

fn scan_code_pair_bounds<const MARKER: char>(
    src: &str,
    start: usize,
    end: usize,
    follows_marker: bool,
    inline_ext: &mut crate::common::extset::InlineRootExtSet,
) -> Option<CodePairBounds> {
    if follows_marker || start >= end {
        return None;
    }

    let bytes = src.as_bytes();
    let marker_width = MARKER.len_utf8();
    let (content_start, marker_len) = if MARKER.is_ascii() {
        let marker = MARKER as u8;
        if bytes[start] != marker {
            return None;
        }
        let mut pos = start + 1;
        while pos < end && bytes[pos] == marker {
            pos += 1;
        }
        (pos, pos - start)
    } else {
        if !src[start..end].starts_with(MARKER) {
            return None;
        }
        let mut pos = start;
        let mut len = 0;
        while src[pos..end].starts_with(MARKER) {
            len += 1;
            pos += marker_width;
        }
        (pos, len)
    };

    if inline_ext
        .get::<CodePairCache<MARKER>>()
        .is_some_and(|cache| {
            cache.scanned && cache.max.get(marker_len).copied().unwrap_or(0) <= start
        })
    {
        return None;
    }

    let mut search = content_start;
    while let Some(offset) = if MARKER.is_ascii() {
        memchr::memchr(MARKER as u8, &bytes[search..end])
    } else {
        src[search..end].find(MARKER)
    } {
        let closer_start = search + offset;
        let (closer_end, closer_len) = if MARKER.is_ascii() {
            let marker = MARKER as u8;
            let mut pos = closer_start + 1;
            while pos < end && bytes[pos] == marker {
                pos += 1;
            }
            (pos, pos - closer_start)
        } else {
            let mut pos = closer_start;
            let mut len = 0;
            while src[pos..end].starts_with(MARKER) {
                len += 1;
                pos += marker_width;
            }
            (pos, len)
        };

        if closer_len == marker_len {
            return Some(CodePairBounds {
                marker_len,
                consumed: closer_end - start,
                content_start,
                content_end: closer_start,
            });
        }

        let cache = inline_ext.get_or_insert_default::<CodePairCache<MARKER>>();
        while cache.max.len() <= closer_len {
            cache.max.push(0);
        }
        // Preserve the farthest position from earlier scans.
        cache.max[closer_len] = cache.max[closer_len].max(closer_start);
        search = closer_end;
    }

    inline_ext
        .get_or_insert_default::<CodePairCache<MARKER>>()
        .scanned = true;
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::extset::InlineRootExtSet;

    #[test]
    fn bounds_scan_unicode_markers_without_building_content() {
        let source = "雪 content 雪";
        let mut scratch = InlineRootExtSet::new();
        let matched =
            scan_code_pair_bounds::<'雪'>(source, 0, source.len(), false, &mut scratch).unwrap();

        assert_eq!(matched.marker_len, 1);
        assert_eq!(matched.consumed, source.len());
        #[cfg(feature = "sourcemap")]
        assert_eq!(matched.content_start, '雪'.len_utf8());
        #[cfg(feature = "sourcemap")]
        assert_eq!(matched.content_end, source.len() - '雪'.len_utf8());
    }

    #[test]
    fn shorter_scan_preserves_cached_later_closers() {
        let source = "```a``b`c``d`e`";
        let mut scratch = InlineRootExtSet::new();
        assert!(
            scan_code_pair_bounds::<'`'>(source, 0, source.len(), false, &mut scratch).is_none()
        );
        let double =
            scan_code_pair_bounds::<'`'>(source, 4, source.len(), false, &mut scratch).unwrap();
        assert_eq!(&source[double.content_start..double.content_end], "b`c");
        let single =
            scan_code_pair_bounds::<'`'>(source, 12, source.len(), false, &mut scratch).unwrap();
        assert_eq!(&source[single.content_start..single.content_end], "e");
    }

    #[test]
    fn bounds_reject_continuation_and_unclosed_runs() {
        let mut scratch = InlineRootExtSet::new();
        assert!(
            scan_code_pair_bounds::<'雪'>("x雪", 0, "x雪".len(), false, &mut scratch).is_none()
        );

        let source = "`x``";
        let mut scratch = InlineRootExtSet::new();
        assert!(
            scan_code_pair_bounds::<'`'>(source, 0, source.len(), false, &mut scratch).is_none()
        );
        assert!(scratch.contains::<CodePairCache<'`'>>());
        // The unclosed two-marker closer was cached; the marker run at its
        // start must not be reused as a shorter opener.
        assert!(
            scan_code_pair_bounds::<'`'>(source, 2, source.len(), false, &mut scratch).is_none()
        );
        // A following marker run is rejected outright.
        assert!(
            scan_code_pair_bounds::<'`'>(source, 3, source.len(), true, &mut scratch).is_none()
        );

        let mut matched_scratch = InlineRootExtSet::new();
        assert!(scan_code_pair_bounds::<'`'>("`ok`", 0, 4, false, &mut matched_scratch).is_some());
        assert!(matched_scratch.is_empty());
    }
}

#[cfg(test)]
mod adapter_tests {
    use super::*;
    use crate::common::extset::InlineRootExtSet;

    #[test]
    fn adapter_keeps_trimmed_source_map_boundaries() {
        let source = "` hi `";
        let mut scratch = InlineRootExtSet::new();
        let matched = scan_code_pair::<'`'>(source, 0, source.len(), false, &mut scratch).unwrap();

        assert_eq!(matched.content, "hi");
        #[cfg(feature = "sourcemap")]
        assert_eq!(matched.content_start, 2);
        #[cfg(feature = "sourcemap")]
        assert_eq!(matched.content_end, 4);
        assert_eq!(matched.consumed, source.len());
    }

    #[test]
    fn adapter_replaces_newlines_in_content() {
        let source = "`a\nb`";
        let mut scratch = InlineRootExtSet::new();
        let matched = scan_code_pair::<'`'>(source, 0, source.len(), false, &mut scratch).unwrap();

        assert_eq!(matched.content, "a b");
        #[cfg(feature = "sourcemap")]
        assert_eq!(matched.content_start, 1);
        #[cfg(feature = "sourcemap")]
        assert_eq!(matched.content_end, 4);
    }
}
