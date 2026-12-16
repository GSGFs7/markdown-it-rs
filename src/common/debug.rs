//! Debug-only diagnostic formatting helpers.

/// Format a UTF-8-safe, truncated excerpt of `source` around `offset`.
///
/// Call this only from panic paths; it allocates a small string.
pub(crate) fn source_snippet(source: &str, offset: usize, max_bytes: usize) -> String {
    if source.is_empty() {
        return "\"\"".to_owned();
    }

    let max_bytes = max_bytes.max(8);
    let mut center = offset.min(source.len());
    while !source.is_char_boundary(center) {
        center -= 1;
    }
    let center_end = source[center..]
        .chars()
        .next()
        .map_or(center, |ch| center + ch.len_utf8());

    let mut start = center.saturating_sub(max_bytes / 2);
    while !source.is_char_boundary(start) {
        start -= 1;
    }

    let mut end = start.saturating_add(max_bytes).min(source.len());
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    if end < center_end {
        end = center_end;
    }
    if end <= start {
        end = source[start..]
            .chars()
            .next()
            .map_or(start, |ch| start + ch.len_utf8());
    }

    let mut excerpt = String::new();
    if start > 0 {
        excerpt.push('…');
    }
    excerpt.push_str(&source[start..end]);
    if end < source.len() {
        excerpt.push('…');
    }
    format!("{excerpt:?}")
}

/// Convenience wrapper using the standard snippet size.
pub(crate) fn source_context(source: &str, offset: usize) -> String {
    source_snippet(source, offset, 80)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippet_truncates_on_utf8_boundaries() {
        let source = "雪雪雪@雪雪雪雪雪雪雪雪雪雪雪雪雪雪雪雪雪雪雪雪";
        let snippet = source_snippet(source, source.find('@').unwrap(), 8);
        assert!(snippet.starts_with('"') && snippet.ends_with('"'));
        assert!(snippet.contains('@'), "{snippet}");
        assert!(snippet.contains('…'), "{snippet}");
        let body = snippet[1..snippet.len() - 1]
            .trim_start_matches('…')
            .trim_end_matches('…');
        assert!(source.contains(body), "{body:?}");
    }

    #[test]
    fn snippet_handles_mid_character_offsets() {
        let source = "前@后";
        let offset = source.find('@').unwrap() + 2;
        let snippet = source_snippet(source, offset, 80);
        assert_eq!(snippet, "\"前@后\"");
    }

    #[test]
    fn snippet_handles_empty_and_end_offsets() {
        assert_eq!(source_snippet("", 0, 80), "\"\"");
        assert_eq!(source_snippet("hello world", 999, 8), "\"…orld\"");
        assert_eq!(source_snippet("hello", 2, usize::MAX), "\"hello\"");
    }

    #[test]
    fn snippet_includes_target_multibyte_char_in_small_window() {
        let source = "a😀a😀😀";
        let second_emoji = 6;
        let snippet = source_snippet(source, second_emoji, 8);
        assert_eq!(snippet, "\"…😀a😀…\"");
    }
}
