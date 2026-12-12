pub(crate) mod blocks;
pub(crate) mod regexps;

use crate::common::utils::is_js_whitespace;

/// Classify raw HTML anchor tags (`<a...>` -> `+1`, `</a...>` -> `-1`, other -> `0`).
///
/// Matches `(?i)^<a(?:>|{JS_WHITESPACE})` and `(?i)^</a{JS_WHITESPACE}*>`.
#[inline]
pub(crate) fn anchor_delta(content: &str) -> i32 {
    let bytes = content.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'<' {
        return 0;
    }

    match bytes[1] {
        b'a' | b'A' => {
            let rest = &content[2..];
            if rest.starts_with('>') || rest.chars().next().is_some_and(is_js_whitespace) {
                1
            } else {
                0
            }
        }
        b'/' if bytes.len() >= 4 && matches!(bytes[2], b'a' | b'A') => {
            if content[3..]
                .trim_start_matches(is_js_whitespace)
                .starts_with('>')
            {
                -1
            } else {
                0
            }
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    use super::anchor_delta;
    use super::regexps::HTML_WHITESPACE;

    #[test]
    fn anchor_delta_matches_reference_regexes() {
        let open_re = Regex::new(&format!("(?i)^<a(?:>|{HTML_WHITESPACE})")).unwrap();
        let close_re = Regex::new(&format!("(?i)^</a{HTML_WHITESPACE}*>")).unwrap();

        let cases = [
            "",
            "<",
            "<a",
            "<a>",
            "<A>",
            "<a/>",
            "<A/>",
            "<a >",
            "<a\thref='x'>",
            "<a\nhref='x'>",
            "<a\u{00a0}href='x'>",
            "<a\u{feff}href='x'>",
            "<a\u{0085}href='x'>",
            "<abbr>",
            "<A1>",
            "</a",
            "</a>",
            "</A>",
            "</a >",
            "</A\t\n>",
            "</a\u{00a0}\u{feff}>",
            "</a\u{0085}>",
            "</a x>",
            "</abbr>",
            "<span>",
            "</span>",
            "<!-- <a> -->",
            "a>",
        ];

        for case in cases {
            let expected = if open_re.is_match(case) {
                1
            } else if close_re.is_match(case) {
                -1
            } else {
                0
            };
            assert_eq!(anchor_delta(case), expected, "mismatch for {case:?}");
        }
    }
}
