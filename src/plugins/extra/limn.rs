//! HTML syntax highlighting with Limn (feature `limn`).
//!
//! Register after CommonMark. Like [the custom callback](super::highlight), this runs
//! on every HTML render and leaves the AST intact. Syntect's parse-time replacements
//! take precedence if both plugins are registered.
//!
//! Only non-empty labelled fences whose language resolves to a registered syntax
//! grammar (excluding `plain` / `text` / `txt` / `plaintext`) are highlighted.
//! Metadata is ignored, so `rust {1,3}` highlights Rust without marking lines,
//! while `rust{1,3}` is looked up as a single language name. All other blocks
//! retain the default HTML escaping and wrapper.
//!
//! Re-exports [`Registry`], [`lang`], [`render`], and [`theme`] from `limn-hl` so
//! callers can configure themes, custom registries, and CSS stylesheets without
//! adding a direct dependency on `limn-hl`.
//!
//! ```rust
//! use markdown_it::{MarkdownIt, plugins};
//!
//! let mut md = MarkdownIt::new();
//! plugins::extra::limn::add(&mut md);
//! assert!(md.render("```rust\nfn main() {}\n```").contains("<span style="));
//! assert_eq!(
//!     md.render("```unknown\n<a>\n```"),
//!     "<pre><code class=\"language-unknown\">&lt;a&gt;\n</code></pre>\n"
//! );
//! ```

use std::fmt;

use ::limn::render::{HtmlOptions, HtmlRenderer, HtmlWrapper};
use ::limn::theme::{GITHUB_LIGHT, Theme};
pub use ::limn::{Registry, lang, render, theme};

use crate::MarkdownIt;
use crate::plugins::extra::highlight;

/// Register Limn with inline GitHub Light styles and all built-in languages.
pub fn add(md: &mut MarkdownIt) {
    add_with_options(md, Options::default());
}

/// Register a reusable Limn renderer with the given settings.
///
/// ```rust
/// use markdown_it::MarkdownIt;
/// use markdown_it::plugins::extra::limn::{self, Options, Registry, Style, lang, render, theme};
///
/// let mut md = MarkdownIt::new();
/// limn::add_with_options(
///     &mut md,
///     Options::new()
///         .with_style(Style::Classes)
///         .with_registry(Registry::new([lang::rs().clone()])),
/// );
///
/// let _css = render::css(&theme::GITHUB_LIGHT, "limn");
/// assert!(md.render("```rs\nfn main() {}\n```").contains("class=\"limn-kwd\""));
/// assert_eq!(
///     md.render("```py\nx = 1\n```"),
///     "<pre><code class=\"language-py\">x = 1\n</code></pre>\n",
/// );
/// ```
pub fn add_with_options(md: &mut MarkdownIt, options: Options<'_>) {
    let Options {
        style,
        registry,
        max_code_bytes,
    } = options;
    let renderer = HtmlRenderer::new(HtmlOptions {
        wrapper: HtmlWrapper::None,
        classes: matches!(style, Style::Classes),
        theme: match style {
            Style::Inline(theme) => Some(theme),
            Style::Classes => None,
        },
        ..Default::default()
    });
    // Limn uses u32 token offsets and preallocates up to 10 bytes per input byte plus 256.
    let limit = max_code_bytes
        .unwrap_or(usize::MAX)
        .min(u32::MAX as usize)
        .min((isize::MAX as usize - 256) / 10);
    highlight::add(md, move |input| {
        if input.lang.is_empty() || input.code.is_empty() || input.code.len() > limit {
            return None;
        }
        let registry = registry.as_ref().unwrap_or_else(|| lang::all());
        // Limn also emits HTML for unknown languages and registers a no-op `plain` grammar
        // whose escaper skips `"`. Keep Markdown's exact escaping instead.
        let grammar = registry.lookup(input.lang)?;
        if grammar.name() == "plain" {
            return None;
        }
        Some(renderer.highlight(registry, input.code, input.lang))
    });
}

/// How Limn styles tokens inside the existing Markdown code wrapper.
#[derive(Debug, Clone, Copy)]
pub enum Style<'a> {
    /// Inline colors from a trusted theme. The surrounding page controls the background.
    Inline(&'a Theme),
    /// Token classes such as `limn-kwd`. Generate a stylesheet with
    /// `render::css(&theme, "limn")`. Because the existing Markdown `<pre><code>`
    /// wrapper does not carry a `.limn` class, the surrounding page controls the
    /// container background and foreground colors (or applies `.limn` itself).
    Classes,
}

/// Settings for [`add_with_options`]. Use [`Options::new`] with builder methods or
/// `..Default::default()` for omitted fields.
#[derive(Clone)]
pub struct Options<'a> {
    /// Defaults to inline GitHub Light colors.
    pub style: Style<'a>,
    /// Restrict languages with a custom registry, e.g. `Registry::new([lang::rs().clone()])`.
    /// By default the shared registry of all built-in languages initializes on the first
    /// eligible fence.
    pub registry: Option<Registry>,
    /// Skip highlighting above this many bytes of decoded code, including newlines.
    /// Defaults to no application limit.
    pub max_code_bytes: Option<usize>,
}

impl<'a> Options<'a> {
    /// Create default Limn highlighting options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set how tokens are styled in HTML output.
    pub fn with_style(mut self, style: Style<'a>) -> Self {
        self.style = style;
        self
    }

    /// Restrict highlighting to languages registered in `registry`.
    pub fn with_registry(mut self, registry: Registry) -> Self {
        self.registry = Some(registry);
        self
    }

    /// Skip highlighting code blocks larger than `max_code_bytes` decoded bytes.
    pub fn with_max_code_bytes(mut self, max_code_bytes: usize) -> Self {
        self.max_code_bytes = Some(max_code_bytes);
        self
    }
}

impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            style: Style::Inline(&GITHUB_LIGHT),
            registry: None,
            max_code_bytes: None,
        }
    }
}

impl fmt::Debug for Options<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("style", &self.style)
            .field("registry", &self.registry.as_ref().map(Registry::names))
            .field("max_code_bytes", &self.max_code_bytes)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    use super::*;

    #[test]
    fn default_escaping_for_skipped_blocks() {
        let plain = MarkdownIt::new();
        let mut md = MarkdownIt::new();
        add(&mut md);
        for source in [
            "```unknown\n<a>&amp;\"雪\"\n```",
            "```plain\n<a>&amp;\"雪\"\n```",
            "```text\n<a>&amp;\"雪\"\n```",
            "```txt\n<a>&amp;\"雪\"\n```",
            "```plaintext\n<a>&amp;\"雪\"\n```",
            "```rust{1,3}\nfn main() {}\n```",
            "```\n<tag>&\"\n```",
            "    <tag>&\"\n",
            "```rust\n```",
        ] {
            assert_eq!(md.render(source), plain.render(source), "{source}");
        }
    }

    #[test]
    fn restricted_registry_and_inclusive_byte_limit() {
        let plain = MarkdownIt::new();
        let mut md = MarkdownIt::new();
        let options = Options::new()
            .with_style(Style::Inline(&theme::GITHUB_LIGHT))
            .with_registry(Registry::new([lang::rs().clone()]))
            .with_max_code_bytes("fn 雪\n".len());
        assert!(format!("{options:?}").contains("[\"rs\"]"));
        add_with_options(&mut md, options);
        assert!(
            md.render("```rs {1}\nfn 雪\n```")
                .starts_with("<pre><code class=\"language-rs\"><span style=")
        );
        for source in ["```rs\nfn 雪!\n```", "```py\nif x:\n```"] {
            assert_eq!(md.render(source), plain.render(source));
        }
    }

    #[test]
    fn token_classes_and_source_round_trip() {
        let mut md = MarkdownIt::new();
        add_with_options(&mut md, Options::new().with_style(Style::Classes));
        let mut inline = MarkdownIt::new();
        add(&mut inline);
        let spans = Regex::new(r#"<span (?:class="limn-[a-z-]+"|style="[^"]*")>|</span>"#).unwrap();
        for (lang, code, tokens) in [
            (
                "rust",
                r##"fn f<'a,T>(x: &'a T){ println!(r#"<&amp;雪>"#); /* a /* b */ c */ }"##,
                &[
                    ("type", "'a"),
                    ("type", "T"),
                    ("func", "println!"),
                    ("str", r##"r#"&lt;&amp;amp;雪&gt;"#"##),
                    ("cmnt", "/* a /* b */ c */"),
                ][..],
            ),
            ("python", "f'hi {x+1}'", &[("var", "x"), ("num", "1")]),
            ("js", "`hi ${x+1}`", &[("var", "x"), ("num", "1")]),
            ("ts", "`hi ${x+1}`", &[("var", "x"), ("num", "1")]),
            (
                "html",
                "<style>body { color: #fff; }</style><script>const x = 1;</script>",
                &[
                    ("prop", "color"),
                    ("num", "#fff"),
                    ("kwd", "const"),
                    ("num", "1"),
                ],
            ),
        ] {
            let source = format!("```{lang}\n{code}\n```");
            let doc = md.parse(&source);
            let html = md.render_document(&doc, "html");
            assert_eq!(html, md.render_document(&doc, "html"));
            for (class, token) in tokens {
                assert!(
                    html.contains(&format!("<span class=\"limn-{class}\">{token}</span>")),
                    "{html}"
                );
            }
            let styled = inline.render(&source);
            assert!(styled.contains("<span style="));
            for html in [html, styled] {
                let inner = html
                    .strip_prefix(&format!("<pre><code class=\"language-{lang}\">"))
                    .unwrap()
                    .strip_suffix("</code></pre>\n")
                    .unwrap();
                let text = spans.replace_all(inner, "");
                assert!(!text.contains('<'));
                assert_eq!(
                    text.replace("&lt;", "<")
                        .replace("&gt;", ">")
                        .replace("&amp;", "&"),
                    format!("{code}\n")
                );
            }
        }
    }

    #[cfg(feature = "syntect")]
    #[test]
    fn syntect_replacements_take_precedence() {
        let mut md = MarkdownIt::new();
        crate::plugins::extra::syntect::add(&mut md);
        let source = "```rust\nfn main() {}\n```";
        let expected = md.render(source);
        assert!(expected.contains("<span"));
        add_with_options(&mut md, Options::new().with_style(Style::Classes));
        assert_eq!(md.render(source), expected);
    }
}
