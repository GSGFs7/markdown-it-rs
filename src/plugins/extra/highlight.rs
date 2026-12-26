//! HTML syntax highlighting for code blocks and a custom highlighting callback.
//!
//! ## Choosing a highlighter
//!
//! Highlighting is off by default. Enabling a Cargo feature makes a backend available.
//! To use it, register the corresponding plugin from [`plugins::extra`](super) after
//! CommonMark setup.
//!
//! - **Limn** is a good starting point for HTML output. Enable `limn` and call
//!   `limn::add`. It highlights labelled fences on each HTML render and preserves
//!   the original code blocks in the AST.
//! - **Syntect** supports highlighting specific lines (e.g. `rust {1,3}`). Enable
//!   `syntect` and call `syntect::add`. It replaces code blocks with highlighted
//!   snippets during parsing, so repeated renders of the same document reuse the HTML.
//! - **Custom callback** lets you use your own highlighter for fenced and indented
//!   code blocks. Call [`highlight::add`](add) without enabling either backend feature.
//!
//! ## Using a custom callback
//!
//! Call [`add`] after [`crate::plugins::cmark::add`] (or on [`MarkdownIt::new`]) to override
//! only the `"html"` renderers for [`CodeFence`] and [`CodeBlock`]. The default
//! `<pre><code ...>…</code></pre>` wrapper, attribute merging,
//! [`RenderOptions::lang_prefix`](crate::render::RenderOptions::lang_prefix), and line breaks
//! are preserved.
//!
//! The callback receives a [`HighlightInput`] whose string fields are borrowed from untrusted
//! Markdown input:
//! - [`HighlightInput::code`] is the decoded code text.
//! - [`HighlightInput::lang`] is the first JS-whitespace-delimited token of the unescaped fence
//!   info string (matching `class="{lang_prefix}{lang}"`), or `""` for unlabelled fenced blocks
//!   and indented blocks. `` ```rust {1,3} `` sets `lang = "rust"`, `meta = "{1,3}"`;
//!   `` ```rust{1,3} `` sets `lang = "rust{1,3}"`, `meta = ""`, keeping the default `class`
//!   output intact.
//! - [`HighlightInput::meta`] is the rest of the unescaped info string, with JS whitespace
//!   trimmed from both ends (or `""`).
//! - [`HighlightInput::kind`] distinguishes [`CodeBlockKind::Fenced`] from
//!   [`CodeBlockKind::Indented`].
//! - Returning `Some(html)` emits it verbatim as **trusted inner HTML** inside `<code>…</code>`;
//!   escape or validate any source, language, or metadata value you interpolate.
//! - Returning `None` falls back to default HTML escaping, with byte-for-byte identical output.
//!
//! The callback runs only during `"html"` rendering (never on [`MarkdownIt::parse`], `"text"`,
//! or `"debug"`), leaving [`CodeFence`]/[`CodeBlock`] nodes intact in the AST. Every HTML
//! render invokes it again, so capture a reusable backend or cache in the closure if needed.
//! If `plugins::extra::syntect` is also registered, its parse-time `SyntectRule` runs first
//! and replaces highlightable code blocks with `SyntectSnippet` nodes, so this renderer
//! only sees the remaining ones.
//!
//! ```rust
//! use markdown_it::render::escape_html;
//! use markdown_it::{MarkdownIt, plugins};
//!
//! let mut md = MarkdownIt::empty();
//! plugins::cmark::add(&mut md);
//! plugins::extra::highlight::add(&mut md, |input| match input.lang {
//!     "rust" => Some(format!("<span class=\"hl\">{}</span>", escape_html(input.code))),
//!     _ => None,
//! });
//!
//! assert_eq!(
//!     md.render("```rust\nlet x = 1 < 2;\n```"),
//!     "<pre><code class=\"language-rust\"><span class=\"hl\">let x = 1 &lt; 2;\n</span></code></pre>\n",
//! );
//! assert_eq!(
//!     md.render("```unknown\n<tag>\n```"),
//!     "<pre><code class=\"language-unknown\">&lt;tag&gt;\n</code></pre>\n",
//! );
//! ```

use std::sync::Arc;

use crate::MarkdownIt;
use crate::common::utils::is_js_whitespace;
use crate::document::Node;
use crate::plugins::cmark::block::code::{CodeBlock, render_code_block_html};
use crate::plugins::cmark::block::fence::{CodeFence, render_code_fence_html};
use crate::render::{NodeRenderer, RenderContext, Writer};

/// Register a custom `"html"` code highlighter for [`CodeFence`] and [`CodeBlock`].
///
/// Must be called after [`crate::plugins::cmark::add`] so the default HTML renderers do not
/// overwrite it. See the [module documentation](self) for the callback contract.
pub fn add<F>(md: &mut MarkdownIt, highlight: F)
where
    F: Fn(HighlightInput<'_>) -> Option<String> + Send + Sync + 'static,
{
    let highlight = Arc::new(highlight);
    md.add_renderer::<CodeFence, _>("html", HighlightCodeFenceRenderer(Arc::clone(&highlight)));
    md.add_renderer::<CodeBlock, _>("html", HighlightCodeBlockRenderer(highlight));
}

/// Kind of CommonMark code block passed to a custom [`add`] highlighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeBlockKind {
    /// A fenced code block (` ``` ` or `~~~`).
    Fenced,
    /// An indented code block.
    Indented,
}

/// Borrowed code block data passed to a custom [`add`] highlighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct HighlightInput<'a> {
    /// Decoded code text (untrusted Markdown input).
    pub code: &'a str,
    /// First JS-whitespace-delimited token of the unescaped fence info string, or `""`.
    pub lang: &'a str,
    /// Remainder of the unescaped fence info string with JS whitespace trimmed, or `""`.
    pub meta: &'a str,
    /// Whether this code block is fenced or indented.
    pub kind: CodeBlockKind,
}

struct HighlightCodeFenceRenderer<F>(Arc<F>);

impl<F> NodeRenderer<CodeFence> for HighlightCodeFenceRenderer<F>
where
    F: Fn(HighlightInput<'_>) -> Option<String> + Send + Sync + 'static,
{
    fn render(
        &self,
        node: &Node,
        fence: &CodeFence,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        render_code_fence_html(
            node,
            fence,
            context,
            output,
            |content, lang, raw_rest, output| {
                let input = HighlightInput {
                    code: content,
                    lang,
                    meta: raw_rest.trim_matches(is_js_whitespace),
                    kind: CodeBlockKind::Fenced,
                };
                if let Some(highlighted) = (self.0)(input) {
                    output.write_str(&highlighted);
                } else {
                    output.write_escaped_html(content);
                }
            },
        );
    }
}

struct HighlightCodeBlockRenderer<F>(Arc<F>);

impl<F> NodeRenderer<CodeBlock> for HighlightCodeBlockRenderer<F>
where
    F: Fn(HighlightInput<'_>) -> Option<String> + Send + Sync + 'static,
{
    fn render(
        &self,
        node: &Node,
        code: &CodeBlock,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        render_code_block_html(node, code, context, output, |content, output| {
            let input = HighlightInput {
                code: content,
                lang: "",
                meta: "",
                kind: CodeBlockKind::Indented,
            };
            if let Some(highlighted) = (self.0)(input) {
                output.write_str(&highlighted);
            } else {
                output.write_escaped_html(content);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{CodeBlockKind, HighlightInput, add};
    use crate::MarkdownIt;
    use crate::plugins::cmark;
    use crate::plugins::cmark::block::code::CodeBlock;
    use crate::plugins::cmark::block::fence::{self, CodeFence};
    use crate::render::{RenderOptions, escape_html};

    fn cmark_parser() -> MarkdownIt {
        let mut md = MarkdownIt::empty();
        cmark::add(&mut md);
        md
    }

    #[test]
    fn fallback_none_matches_default_output_byte_for_byte() {
        let default_md = cmark_parser();
        let mut highlight_md = cmark_parser();
        add(&mut highlight_md, |_| None);

        let long_code = format!(
            "```rust\n{}```\n",
            "let x = \"<tag>&amp;雪\";\n".repeat(4_096)
        );
        let cases = [
            "```unknown\nfn main() {}\n```",
            "```\nplain fence\n```",
            "```rust\n```",
            "```\n```",
            "```",
            "```\n",
            "```\ntext",
            "```\ntext\n",
            "~~~\ntext",
            "```html\n<script>alert(\"x\")</script> &amp; &lt;tag&gt;\n```",
            "```rust {1,3}\nlet a = 1 < 2 && 3 > 2;\n```",
            "```rust{1,3}\nlet a = 1;\n```",
            "```a\"&<b\t{1,3}\ncode\n```",
            "```\u{feff}js\u{feff}extra\ncode\u{feff}\n```",
            "```js&#10;extra\ncode\n```",
            "```js&amp;x\u{feff}extra\ncode\n```",
            "    indented <tag> &amp; \"quote\"\n    line 2\n",
            "paragraph\n\n    indented after paragraph\n",
            "- a\n  ```\n  code\n  ```\n- d\n",
            "- ```\n  text",
            "> ```\n> text",
            "- item\n\n      indented in list\n",
            long_code.as_str(),
        ];

        for source in cases {
            assert_eq!(
                highlight_md.render(source),
                default_md.render(source),
                "fallback output differed for {source:?}",
            );
        }
    }

    #[test]
    fn preserves_attrs_and_lang_prefix_for_fences_and_indented_blocks() {
        let default_md = cmark_parser();
        let mut highlight_md = cmark_parser();
        add(&mut highlight_md, |input| {
            if input.kind == CodeBlockKind::Fenced && input.lang == "rust" {
                Some(format!(
                    "<span data-meta=\"{}\">{}</span>",
                    escape_html(input.meta),
                    escape_html(input.code)
                ))
            } else if input.kind == CodeBlockKind::Indented && input.code.starts_with("INDENT") {
                Some(format!("<em>{}</em>", escape_html(input.code)))
            } else {
                None
            }
        });

        let source = "```rust {1,3}\nfn main() {}\n```\n\n```\nINDENT\n```\n\n    INDENT\n\n---\n\n    plain\n";
        let mut default_doc = default_md.parse(source);
        let mut highlight_doc = highlight_md.parse(source);
        for doc in [&mut default_doc, &mut highlight_doc] {
            let children: Vec<_> = doc.children(doc.root()).to_vec();
            for (index, id) in children.into_iter().enumerate() {
                if doc.node(id).is::<CodeFence>() || doc.node(id).is::<CodeBlock>() {
                    doc.node_mut(id).attrs_mut().extend([
                        ("id".into(), format!("blk-{index}")),
                        ("class".into(), "custom".into()),
                    ]);
                }
            }
        }

        let mut none_md = cmark_parser();
        add(&mut none_md, |_| None);
        let custom_opts = RenderOptions::new().with_lang_prefix("lang-");
        assert_eq!(
            none_md
                .renderers
                .render(&highlight_doc, "html", &custom_opts),
            default_md
                .renderers
                .render(&default_doc, "html", &custom_opts),
        );

        assert_eq!(
            highlight_md
                .renderers
                .render(&highlight_doc, "html", &custom_opts),
            concat!(
                "<pre><code id=\"blk-0\" class=\"custom lang-rust\"><span data-meta=\"{1,3}\">fn main() {}\n</span></code></pre>\n",
                "<pre><code id=\"blk-1\" class=\"custom\">INDENT\n</code></pre>\n",
                "<pre><code id=\"blk-2\" class=\"custom\"><em>INDENT\n</em></code></pre>\n",
                "<hr>\n",
                "<pre><code id=\"blk-4\" class=\"custom\">plain\n</code></pre>\n",
            ),
        );

        fence::set_lang_prefix(&mut highlight_md, "");
        assert_eq!(
            highlight_md.render("```rust\nx\n```"),
            "<pre><code class=\"rust\"><span data-meta=\"\">x\n</span></code></pre>\n",
        );
    }

    #[test]
    fn passes_expected_arguments_for_info_strings_aliases_and_indented_blocks() {
        let seen = Arc::new(Mutex::new(
            Vec::<(String, String, String, CodeBlockKind)>::new(),
        ));
        let seen_ref = Arc::clone(&seen);

        let mut md = cmark_parser();
        add(
            &mut md,
            move |HighlightInput {
                      code,
                      lang,
                      meta,
                      kind,
                      ..
                  }| {
                seen_ref.lock().unwrap().push((
                    code.to_owned(),
                    lang.to_owned(),
                    meta.to_owned(),
                    kind,
                ));
                let canonical = match lang {
                    "rs" => "rust",
                    other => other.split_once('{').map_or(other, |(name, _)| name),
                };
                if canonical == "rust" {
                    Some(format!("<span class=\"ok\">{}</span>", escape_html(code)))
                } else {
                    None
                }
            },
        );

        let html = md.render(concat!(
            "```rs\nlet a = 1;\n```\n\n",
            "```rust {1,3} title=\"hi\"\nlet b = 2;\n```\n\n",
            "```rust{1,3}\nlet c = 3;\n```\n\n",
            "```\u{feff}js&amp;x\u{feff}  meta &lt;1&gt; \u{feff}\nlet d = 4;\n```\n\n",
            "```js&#10;extra\nlet e = 5;\n```\n\n",
            "```c\\+\\+ title\\=\"a\"\nint f = 6;\n```\n\n",
            "```\nno lang\n```\n\n",
            "    indented\n",
        ));

        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                (
                    "let a = 1;\n".into(),
                    "rs".into(),
                    "".into(),
                    CodeBlockKind::Fenced,
                ),
                (
                    "let b = 2;\n".into(),
                    "rust".into(),
                    "{1,3} title=\"hi\"".into(),
                    CodeBlockKind::Fenced,
                ),
                (
                    "let c = 3;\n".into(),
                    "rust{1,3}".into(),
                    "".into(),
                    CodeBlockKind::Fenced,
                ),
                (
                    "let d = 4;\n".into(),
                    "js&x".into(),
                    "meta <1>".into(),
                    CodeBlockKind::Fenced,
                ),
                (
                    "let e = 5;\n".into(),
                    "js".into(),
                    "extra".into(),
                    CodeBlockKind::Fenced,
                ),
                (
                    "int f = 6;\n".into(),
                    "c++".into(),
                    "title=\"a\"".into(),
                    CodeBlockKind::Fenced,
                ),
                (
                    "no lang\n".into(),
                    "".into(),
                    "".into(),
                    CodeBlockKind::Fenced,
                ),
                (
                    "indented\n".into(),
                    "".into(),
                    "".into(),
                    CodeBlockKind::Indented,
                ),
            ],
        );
        assert!(
            html.contains("<code class=\"language-rs\"><span class=\"ok\">let a = 1;\n</span>")
        );
        assert!(
            html.contains("<code class=\"language-rust\"><span class=\"ok\">let b = 2;\n</span>")
        );
        assert!(
            html.contains(
                "<code class=\"language-rust{1,3}\"><span class=\"ok\">let c = 3;\n</span>"
            )
        );
        assert!(html.contains("<code class=\"language-js&amp;x\">let d = 4;\n</code>"));
        assert!(html.contains("<code class=\"language-js\">let e = 5;\n</code>"));
        assert!(html.contains("<code class=\"language-c++\">int f = 6;\n</code>"));
    }

    #[test]
    fn trusted_html_is_not_double_escaped_and_empty_and_unclosed_fences_work() {
        let mut md = cmark_parser();
        add(&mut md, |input| match input.lang {
            "html-inner" => Some(format!(
                "<span class=\"raw\">{}</span>",
                escape_html(input.code)
            )),
            "empty" => Some(String::new()),
            "placeholder" if input.code.is_empty() => Some("<span class=\"empty\"></span>".into()),
            "unclosed" => Some(format!(
                "<span class=\"u\">{}</span>",
                escape_html(input.code)
            )),
            _ => None,
        });

        assert_eq!(
            md.render("```html-inner\n<div>&amp;\"x\"</div>\n```"),
            "<pre><code class=\"language-html-inner\"><span class=\"raw\">&lt;div&gt;&amp;amp;&quot;x&quot;&lt;/div&gt;\n</span></code></pre>\n",
        );
        assert_eq!(
            md.render("```empty\nignored\n```"),
            "<pre><code class=\"language-empty\"></code></pre>\n",
        );
        assert_eq!(
            md.render("```placeholder\n```"),
            "<pre><code class=\"language-placeholder\"><span class=\"empty\"></span></code></pre>\n",
        );
        assert_eq!(
            md.render("```unclosed\ntext"),
            "<pre><code class=\"language-unclosed\"><span class=\"u\">text</span></code></pre>\n",
        );
        assert_eq!(
            md.render("```fallback-unclosed\ntext"),
            "<pre><code class=\"language-fallback-unclosed\">text</code></pre>\n",
        );
    }

    #[test]
    fn runs_only_during_html_render_preserves_ast_and_supports_non_clone_cache() {
        // Deliberately not Clone.
        struct CachingBackend {
            calls: Arc<AtomicUsize>,
            misses: Arc<AtomicUsize>,
            cache: Mutex<HashMap<(String, String), String>>,
        }

        impl CachingBackend {
            fn highlight(&self, input: HighlightInput<'_>) -> Option<String> {
                self.calls.fetch_add(1, Ordering::Relaxed);
                if input.lang.is_empty() {
                    return None;
                }
                let key = (input.lang.to_owned(), input.code.to_owned());
                let mut cache = self.cache.lock().unwrap();
                if let Some(hit) = cache.get(&key) {
                    return Some(hit.clone());
                }
                self.misses.fetch_add(1, Ordering::Relaxed);
                let rendered = format!("<span>{}</span>", escape_html(input.code));
                cache.insert(key, rendered.clone());
                Some(rendered)
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let misses = Arc::new(AtomicUsize::new(0));
        let backend = CachingBackend {
            calls: Arc::clone(&calls),
            misses: Arc::clone(&misses),
            cache: Mutex::new(HashMap::new()),
        };

        let mut md = cmark_parser();
        add(&mut md, move |input| backend.highlight(input));

        let document = md.parse("```rust\nfn main() {}\n```\n\n    indented\n");
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        let children = document.children(document.root());
        assert_eq!(children.len(), 2);
        let fence = document.node(children[0]).cast::<CodeFence>().unwrap();
        assert_eq!(fence.info, "rust");
        assert_eq!(fence.as_str(), "fn main() {}\n");
        let block = document.node(children[1]).cast::<CodeBlock>().unwrap();
        assert_eq!(block.as_str(), "indented\n");

        assert_eq!(
            md.render_document(&document, "text"),
            "fn main() {}\nindented\n"
        );
        let debug = md.render_document(&document, "debug");
        assert!(debug.contains("CodeFence"));
        assert!(debug.contains("CodeBlock"));
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        let first = md.render_document(&document, "html");
        let second = md.render_document(&document, "html");
        assert_eq!(first, second);
        assert_eq!(calls.load(Ordering::Relaxed), 4);
        assert_eq!(misses.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn cmark_added_after_highlight_overwrites_html_renderers() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);

        let mut md = MarkdownIt::empty();
        add(&mut md, move |input| {
            calls_ref.fetch_add(1, Ordering::Relaxed);
            Some(format!("<b>{}</b>", escape_html(input.code)))
        });
        cmark::add(&mut md);

        assert_eq!(
            md.render("```rust\nx\n```"),
            "<pre><code class=\"language-rust\">x\n</code></pre>\n",
        );
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }

    #[cfg(feature = "syntect")]
    #[test]
    fn syntect_replaces_nodes_during_parse_even_when_highlight_is_added_later() {
        use crate::plugins::extra::syntect::{self, SyntectRule, SyntectSnippet};

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);

        let mut md = cmark_parser();
        syntect::add(&mut md);
        add(&mut md, move |input| {
            calls_ref.fetch_add(1, Ordering::Relaxed);
            Some(format!("<custom>{}</custom>", escape_html(input.code)))
        });

        let source = "```rust\nfn main() {}\n```\n\n    plain\n";
        let doc = md.parse(source);
        for &child in doc.children(doc.root()) {
            assert!(doc.node(child).is::<SyntectSnippet>());
        }
        let html = md.render_document(&doc, "html");
        assert!(html.contains("syntect-line"));
        assert!(!html.contains("<custom>"));
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        md.remove_rule::<SyntectRule>();
        let html = md.render(source);
        assert!(html.contains("<custom>fn main() {}\n</custom>"));
        assert!(html.contains("<custom>plain\n</custom>"));
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }
}
