//! Autolinks
//!
//! `<https://example.org>`
//!
//! <https://spec.commonmark.org/0.30/#autolinks>
use std::borrow::Cow;

use crate::MarkdownIt;
use crate::document::TextSpecial;
use crate::links::{LinkFormatter, prepare_link_destination};
use crate::parser::inline::{InlineRule, InlineState};
use crate::render::{LinkHtmlRenderer, LinkValue, TransparentRenderer};

#[derive(Debug)]
pub struct Autolink {
    pub url: String,
}

impl LinkValue for Autolink {
    fn href(&self) -> &str {
        &self.url
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.inline.add_rule::<AutolinkScanner>();
    md.add_renderer::<Autolink, _>("html", LinkHtmlRenderer::<Autolink>::new());
    md.add_renderer::<Autolink, _>("text", TransparentRenderer);
}

/// Match CommonMark URI autolink syntax:
/// `^[a-zA-Z][a-zA-Z0-9+.-]{1,31}:[^<>\x00-\x20]*$`
fn is_uri_autolink(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() {
        return false;
    }

    // Scheme length is 2..=32 bytes, so `:` must appear at index 2..=32.
    let max_colon = bytes.len().min(33);
    let mut i = 1;
    while i < max_colon {
        let b = bytes[i];
        if b == b':' {
            if i < 2 {
                return false;
            }
            // Non-ASCII UTF-8 bytes are all `>= 0x80`, so `b > 0x20` matches
            // `[^<>\x00-\x20]` exactly while `<` and `>` are also rejected.
            return bytes[i + 1..]
                .iter()
                .all(|&b| b > 0x20 && b != b'<' && b != b'>');
        }
        if !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')) {
            return false;
        }
        i += 1;
    }
    false
}

#[inline]
fn is_email_local_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'.' | b'!'
                | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'/'
                | b'='
                | b'?'
                | b'^'
                | b'_'
                | b'`'
                | b'{'
                | b'|'
                | b'}'
                | b'~'
                | b'-'
        )
}

/// Match CommonMark email autolink syntax:
/// `^[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*$`
fn is_email_autolink(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    let Some(at) = memchr::memchr(b'@', bytes) else {
        return false;
    };
    if at == 0 || at + 1 >= bytes.len() {
        return false;
    }
    if !bytes[..at].iter().all(|&b| is_email_local_byte(b)) {
        return false;
    }
    bytes[at + 1..].split(|&b| b == b'.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label[0].is_ascii_alphanumeric()
            && label[label.len() - 1].is_ascii_alphanumeric()
            && label
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

#[doc(hidden)]
pub struct AutolinkScanner;

struct AutolinkMatch {
    consumed: usize,
    #[cfg(feature = "sourcemap")]
    label_start: usize,
    #[cfg(feature = "sourcemap")]
    label_end: usize,
    destination: String,
    label: String,
}

impl InlineRule for AutolinkScanner {
    const MARKER: char = '<';
    const NAMES: &'static [&'static str] = &["autolink"];

    fn check(context: &mut InlineState<'_>) -> Option<usize> {
        match scan_autolink(
            context.remaining(),
            context.markdown_it().link_formatter.as_ref(),
        ) {
            Some(matched) => Some(matched.consumed),
            None => None,
        }
    }

    fn run(
        state: &mut crate::parser::inline::InlineState<'_>,
    ) -> Option<(Option<crate::document::NodeId>, usize)> {
        let matched = scan_autolink(
            state.remaining(),
            state.markdown_it().link_formatter.as_ref(),
        )?;

        #[cfg(feature = "sourcemap")]
        let start = state.pos;

        let child = state
            .document
            .create_node(TextSpecial::from_same(matched.label, "autolink"));

        #[cfg(feature = "sourcemap")]
        {
            let srcmap = state.get_map(start + matched.label_start, start + matched.label_end);
            state.document.node_mut(child).set_srcmap(srcmap);
        }

        let container = state.document.create_node(Autolink {
            url: matched.destination,
        });
        state.document.push_child(container, child);

        Some((Some(container), matched.consumed))
    }
}

fn scan_autolink(src: &str, formatter: &dyn LinkFormatter) -> Option<AutolinkMatch> {
    if !src.starts_with('<') {
        return None;
    }

    let label_end = 1 + memchr::memchr2(b'<', b'>', &src.as_bytes()[1..])?;
    if src.as_bytes()[label_end] == b'<' {
        return None;
    }

    let raw = &src[1..label_end];
    let is_uri = is_uri_autolink(raw);
    if !is_uri && !is_email_autolink(raw) {
        return None;
    }

    let source = if is_uri {
        Cow::Borrowed(raw)
    } else {
        Cow::Owned(format!("mailto:{raw}"))
    };
    let destination = prepare_link_destination(formatter, &source)?;

    Some(AutolinkMatch {
        consumed: label_end + 1,
        #[cfg(feature = "sourcemap")]
        label_start: 1,
        #[cfg(feature = "sourcemap")]
        label_end,
        destination,
        label: formatter.normalize_link_text(raw),
    })
}

#[cfg(test)]
mod tests {
    use crate::MarkdownIt;

    fn parser() -> MarkdownIt {
        let mut md = MarkdownIt::empty();
        crate::plugins::cmark::block::paragraph::add(&mut md);
        super::add(&mut md);
        md
    }

    fn render_html(md: &MarkdownIt, src: &str) -> String {
        md.render(src)
    }

    #[test]
    fn decodes_empty_punycode_label() {
        let md = parser();
        assert_eq!(
            md.render("<http://xn--.com/>\n"),
            "<p><a href=\"http://xn--.com/\">http://.com/</a></p>\n"
        );
    }

    #[test]
    fn renders_autolinks() {
        let md = parser();
        let cases: &[(&str, &str)] = &[
            (
                "<http://foo.bar.baz>",
                "<p><a href=\"http://foo.bar.baz\">http://foo.bar.baz</a></p>",
            ),
            (
                "<https://foo.bar.baz/test?q=hello&id=22>",
                "<p><a href=\"https://foo.bar.baz/test?q=hello&amp;id=22\">https://foo.bar.baz/test?q=hello&amp;id=22</a></p>",
            ),
            (
                "<irc://foo.bar:2233/baz>",
                "<p><a href=\"irc://foo.bar:2233/baz\">irc://foo.bar:2233/baz</a></p>",
            ),
            (
                "<MAILTO:FOO@BAR.BAZ>",
                "<p><a href=\"MAILTO:FOO@BAR.BAZ\">MAILTO:FOO@BAR.BAZ</a></p>",
            ),
            (
                "<foo.bar@example.com>",
                "<p><a href=\"mailto:foo.bar@example.com\">foo.bar@example.com</a></p>",
            ),
            (
                "<xn--n3h@xn--n3h.net>",
                "<p><a href=\"mailto:xn--n3h@xn--n3h.net\">xn--n3h@xn--n3h.net</a></p>",
            ),
            (
                "<foo+bar@example.com>",
                "<p><a href=\"mailto:foo+bar@example.com\">foo+bar@example.com</a></p>",
            ),
            (
                "<https://例子.example/path>",
                "<p><a href=\"https://xn--fsqu00a.example/path\">https://例子.example/path</a></p>",
            ),
            (
                "<javascript:alert(1)>",
                "<p>&lt;javascript:alert(1)&gt;</p>",
            ),
            ("<foo.bar.baz>", "<p>&lt;foo.bar.baz&gt;</p>"),
            ("<https://foo bar>", "<p>&lt;https://foo bar&gt;</p>"),
            (
                "<<https://example.com>",
                "<p>&lt;<a href=\"https://example.com\">https://example.com</a></p>",
            ),
            ("<https://example.com", "<p>&lt;https://example.com</p>"),
            (
                r"<https://example.com/\foo>",
                "<p><a href=\"https://example.com/%5Cfoo\">https://example.com/\\foo</a></p>",
            ),
        ];

        for (src, expected) in cases {
            assert_eq!(render_html(&md, src).trim(), *expected, "for {src:?}");
        }
    }

    #[test]
    fn replaces_nul_before_matching_autolinks() {
        let md = parser();
        for (source, expected) in [
            (
                "<javascriript:ale:)b\x000>)>",
                "<p><a href=\"javascriript:ale:)b%EF%BF%BD0\">javascriript:ale:)b�0</a>)&gt;</p>\n",
            ),
            (
                "<https://example.com/a\0b>",
                "<p><a href=\"https://example.com/a%EF%BF%BDb\">https://example.com/a�b</a></p>\n",
            ),
            (
                "<javascript:ale\0rt(1)>",
                "<p>&lt;javascript:ale�rt(1)&gt;</p>\n",
            ),
            ("<a\0b@example.com>", "<p>&lt;a�b@example.com&gt;</p>\n"),
            (
                "<https://example.com/\0 x>",
                "<p>&lt;https://example.com/� x&gt;</p>\n",
            ),
        ] {
            assert_eq!(md.render(source), expected, "{source:?}");
        }
    }

    #[test]
    #[cfg(feature = "sourcemap")]
    fn nul_autolink_source_maps_use_normalized_byte_offsets() {
        let md = parser();
        let source = "雪 <ab:é\0x> 尾";
        let normalized = "雪 <ab:é\u{fffd}x> 尾";
        let document = md.parse(source);
        assert_eq!(document.source_len(), normalized.len());
        let start = normalized.find('<').unwrap();
        let end = normalized.find('>').unwrap();
        let mut found = false;
        for node in document.subtree(document.root()) {
            if node.is::<super::Autolink>() {
                found = true;
                assert_eq!(node.srcmap().unwrap().get_byte_offsets(), (start, end + 1));
            } else if let Some(text) = node.cast::<crate::document::TextSpecial>() {
                assert_eq!(text.content(), "ab:é�x");
                assert_eq!(node.srcmap().unwrap().get_byte_offsets(), (start + 1, end));
            }
        }
        assert!(found);
    }

    #[test]
    #[cfg(feature = "sourcemap")]
    fn direct_autolink_source_maps() {
        use crate::document::TextSpecial;

        let md = parser();
        let document = md.parse("x <https://example.test> y");

        let spans: Vec<_> = document
            .subtree(document.root())
            .filter_map(|node| {
                if node.is::<super::Autolink>() {
                    Some(("autolink", node.srcmap()?.get_byte_offsets()))
                } else if node
                    .cast::<TextSpecial>()
                    .is_some_and(|text| text.info() == "autolink")
                {
                    Some(("label", node.srcmap()?.get_byte_offsets()))
                } else {
                    None
                }
            })
            .collect();

        assert_eq!(spans, vec![("autolink", (2, 24)), ("label", (3, 23)),],);
    }

    #[test]
    fn byte_matchers_match_reference_regexes() {
        let uri_re =
            regex::Regex::new(r"^([a-zA-Z][a-zA-Z0-9+.\-]{1,31}):([^<>\x00-\x20]*)$").unwrap();
        let email_re = regex::Regex::new(r"^([a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*)$")
            .unwrap();

        let scheme_32 = format!("{}:ok", "a".repeat(32));
        let scheme_33 = format!("{}:no", "a".repeat(33));
        let label_63 = format!("u@{}.com", "a".repeat(63));
        let label_64 = format!("u@{}.com", "a".repeat(64));
        let long_unclosed = format!("<https://example.com/{}", "a".repeat(1024));

        let cases = [
            "",
            ":",
            "a:",
            "ab:",
            "ab:c",
            "a+.-9:path",
            "1a:path",
            "a_b:path",
            scheme_32.as_str(),
            scheme_33.as_str(),
            "https://user:pass@example.com/path?a=1&b=2#frag",
            "mailto:foo@bar.baz",
            "http://example.com/\x7f",
            "http://example.com/\x1f",
            "http://example.com/ space",
            "http://example.com/<bad>",
            "https://例子.example/路径",
            "span",
            "/span",
            "a href=\"https://example.com\"",
            "br/",
            "!-- comment --",
            "@example.com",
            "a@",
            "a@b",
            "a@b.c",
            "a@b-c.d",
            "a@-b.c",
            "a@b-.c",
            "a@b..c",
            "a@.b",
            "a@b.",
            "a@b@c.com",
            "a!#$%&'*+/=?^_`{|}~-.b@example.com",
            "a(b)@example.com",
            "a b@example.com",
            "例子@example.com",
            label_63.as_str(),
            label_64.as_str(),
        ];

        for raw in cases {
            assert_eq!(
                super::is_uri_autolink(raw),
                uri_re.is_match(raw),
                "URI mismatch for {raw:?}"
            );
            assert_eq!(
                super::is_email_autolink(raw),
                email_re.is_match(raw),
                "Email mismatch for {raw:?}"
            );
        }

        // Long unclosed input and URI containing `@`
        let md = parser();
        assert_eq!(
            md.render(&long_unclosed),
            format!("<p>&lt;{}</p>\n", &long_unclosed[1..])
        );
        assert_eq!(
            md.render("<https://user@example.com/a>"),
            "<p><a href=\"https://user@example.com/a\">https://user@example.com/a</a></p>\n"
        );
    }
}
