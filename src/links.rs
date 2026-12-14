//! Parser-level link validation and normalization policy.
//!
//! [`LinkFormatter`] is invoked during parsing (by link, autolink, reference,
//! and linkify rules) to normalize destinations and filter unsafe URL schemes
//! before AST nodes are constructed.
//!
//! Low-level URL percent-encoding, decoding, and punycode conversion are
//! delegated to the companion `markdown-it-rs-url` crate (`mdurl`); this module
//! defines the parser's pluggable policy trait and its default
//! markdown-it.js-compatible implementation ([`MDLinkFormatter`]).

use std::fmt::Debug;

/// Pluggable policy for validating and normalizing link destinations during parsing.
///
/// Implementations must be deterministic for a given input URL: boundary
/// scanners may cache link and paired-span probe outcomes within one inline
/// parse session.
pub trait LinkFormatter: Debug + Send + Sync {
    /// Validate link url, return `Some(())` if it is allowed
    /// and `None` if it is a security risk.
    fn validate_link(&self, url: &str) -> Option<()>;

    /// Encode link url to a machine-readable format,
    /// which includes url-encoding, punycode, etc.
    fn normalize_link(&self, url: &str) -> String;

    /// Decode link url to a human-readable format.
    fn normalize_link_text(&self, url: &str) -> String;
}

/// Default link validator and formatter for markdown-it.
///
/// This validator can prohibit more than really needed to prevent XSS. It's a
/// tradeoff to keep code simple and to be secure by default.
///
/// If you need different setup - override validator method as you wish. Or
/// replace it with dummy function and use external sanitizer.
///
#[derive(Default, Debug)]
pub struct MDLinkFormatter;

impl MDLinkFormatter {
    /// Create a default [`MDLinkFormatter`].
    pub fn new() -> Self {
        Self
    }
}

fn has_script_scheme(url: &[u8], prefix: &[u8]) -> bool {
    let Some((head, suffix)) = url.split_at_checked(prefix.len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case(prefix) {
        return false;
    }

    // Preserve the previous Unicode regex's case folding for long s (U+017F).
    let (suffix, expected) = match suffix.strip_prefix("ſ".as_bytes()) {
        Some(rest) => (rest, b"cript:".as_slice()),
        None => (suffix, b"script:".as_slice()),
    };
    suffix
        .get(..expected.len())
        .is_some_and(|actual| actual.eq_ignore_ascii_case(expected))
}

impl LinkFormatter for MDLinkFormatter {
    fn validate_link(&self, url: &str) -> Option<()> {
        // url should be normalized at this point, and existing entities are decoded.
        // The ASCII prefixes mirror markdown-it.js:
        //   BAD_PROTO_RE = /^(vbscript|javascript|file|data):/i
        //   GOOD_DATA_RE = /^data:image\/(gif|png|jpeg|webp);/i
        let bytes = url.as_bytes();
        let Some(&first) = bytes.first() else {
            return Some(());
        };
        let allowed = match first | 0x20 {
            b'v' => !has_script_scheme(bytes, b"vb"),
            b'j' => !has_script_scheme(bytes, b"java"),
            b'f' => !(bytes.len() >= 5 && bytes[..5].eq_ignore_ascii_case(b"file:")),
            b'd' => {
                if bytes.len() >= 5 && bytes[..5].eq_ignore_ascii_case(b"data:") {
                    let rest = &bytes[5..];
                    if rest.len() >= 6 && rest[..6].eq_ignore_ascii_case(b"image/") {
                        let mime = &rest[6..];
                        (mime.len() >= 4 && mime[..4].eq_ignore_ascii_case(b"gif;"))
                            || (mime.len() >= 4 && mime[..4].eq_ignore_ascii_case(b"png;"))
                            || (mime.len() >= 5 && mime[..5].eq_ignore_ascii_case(b"jpeg;"))
                            || (mime.len() >= 5 && mime[..5].eq_ignore_ascii_case(b"webp;"))
                    } else {
                        false
                    }
                } else {
                    true
                }
            }
            _ => true,
        };
        allowed.then_some(())
    }

    fn normalize_link(&self, url: &str) -> String {
        mdurl::format_url_for_computers(url)
    }

    fn normalize_link_text(&self, url: &str) -> String {
        mdurl::decode_url_for_display(url)
    }
}

/// Normalize the destination and return it if the formatter accepts it.
pub(crate) fn prepare_link_destination(formatter: &dyn LinkFormatter, url: &str) -> Option<String> {
    let href = formatter.normalize_link(url);
    formatter.validate_link(&href)?;
    Some(href)
}

#[cfg(test)]
mod tests {
    use super::{LinkFormatter, MDLinkFormatter, prepare_link_destination};

    #[test]
    fn prepared_destination_normalizes_and_rejects() {
        let fmt = MDLinkFormatter::new();
        assert_eq!(
            prepare_link_destination(&fmt, "https://例子.example/path").as_deref(),
            Some("https://xn--fsqu00a.example/path")
        );
        assert!(prepare_link_destination(&fmt, "javascript:alert(1)").is_none());
    }

    #[test]
    fn should_allow_normal_urls() {
        let fmt = MDLinkFormatter::new();
        assert!(fmt.validate_link("http://example.org").is_some());
        assert!(fmt.validate_link("HTTPS://example.org").is_some());
    }

    #[test]
    fn should_allow_plain_text() {
        let fmt = MDLinkFormatter::new();
        assert!(fmt.validate_link("javascript").is_some());
        assert!(fmt.validate_link("/javascript:link").is_some());
    }

    #[test]
    fn should_not_allow_some_protocols() {
        let fmt = MDLinkFormatter::new();
        assert!(fmt.validate_link("javascript:alert(1)").is_none());
        assert!(fmt.validate_link("JAVASCRIPT:alert(1)").is_none());
        assert!(fmt.validate_link("vbscript:alert(1)").is_none());
        assert!(fmt.validate_link("VbScript:alert(1)").is_none());
        assert!(fmt.validate_link("file:///123").is_none());
    }

    #[test]
    fn validate_link_preserves_unicode_script_scheme_case_folding() {
        let fmt = MDLinkFormatter::new();
        assert!(fmt.validate_link("JavaſCrIpT:").is_none());
        assert!(fmt.validate_link("VBſCRIPT:").is_none());
        assert!(fmt.validate_link("JavaſCrIpT").is_some());
    }

    #[test]
    fn should_not_allow_data_url_except_whitelisted() {
        let fmt = MDLinkFormatter::new();
        assert!(
            fmt.validate_link(
                "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7"
            )
            .is_some()
        );
        assert!(
            fmt.validate_link("data:text/html;base64,PHNjcmlwdD5hbGVydCgnWFNTJyk8L3NjcmlwdD4K")
                .is_none()
        );
        assert!(fmt.validate_link("DATA:IMAGE/PNG;base64,AA").is_some());
        assert!(fmt.validate_link("Data:Image/Jpeg;base64,AA").is_some());
        assert!(fmt.validate_link("data:image/webp;base64,AA").is_some());
        assert!(fmt.validate_link("data:image/svg+xml;base64,AA").is_none());
        assert!(
            fmt.validate_link("data:image/png,missing-semicolon")
                .is_none()
        );
        assert!(fmt.validate_link("data:image/jpegx;base64,AA").is_none());
        assert!(fmt.validate_link("data").is_some());
        assert!(fmt.validate_link("").is_some());
        assert!(fmt.validate_link("file:///123").is_none());
        assert!(fmt.validate_link("FILE:///123").is_none());
        assert!(fmt.validate_link("file").is_some());
    }

    #[test]
    fn prepared_destination_handles_whitespace_userinfo_percent_and_custom_formatter() {
        let fmt = MDLinkFormatter::new();
        // Leading JS whitespace is trimmed during normalization before validation.
        assert!(prepare_link_destination(&fmt, " \t\u{feff}javascript:alert(1)").is_none());
        assert!(prepare_link_destination(&fmt, "\u{00a0}DATA:text/html,hi").is_none());
        assert_eq!(
            prepare_link_destination(&fmt, "https://你:好@クロ.com/a%20b?k=1#f").as_deref(),
            Some("https://%E4%BD%A0:%E5%A5%BD@xn--pckwg.com/a%20b?k=1#f")
        );

        #[derive(Debug)]
        struct CustomFormatter;
        impl LinkFormatter for CustomFormatter {
            fn validate_link(&self, url: &str) -> Option<()> {
                url.starts_with("custom:").then_some(())
            }
            fn normalize_link(&self, url: &str) -> String {
                format!("custom:{url}")
            }
            fn normalize_link_text(&self, url: &str) -> String {
                url.to_owned()
            }
        }
        let mut md = crate::MarkdownIt::new();
        md.link_formatter = Box::new(CustomFormatter);
        assert_eq!(
            md.render("[a](/plain) ![b](/img\\*1) ![d](</img\\>>) [c]\n\n[c]: /ref"),
            "<p><a href=\"custom:/plain\">a</a> <img src=\"custom:/img*1\" alt=\"b\"> <img src=\"custom:/img&gt;\" alt=\"d\"> <a href=\"custom:/ref\">c</a></p>\n"
        );
    }
}
