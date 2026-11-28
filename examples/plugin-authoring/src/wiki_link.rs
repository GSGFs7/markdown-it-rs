//! Low-level inline reference-link plugin.
//!
//! Resolves `@{key}` against the document's [`ReferenceMap`] and suppresses
//! nested anchor tags whenever [`InlineState::in_link`] is true (including
//! inside Markdown links, raw HTML `<a>` tags, and HTML5 `<a/>`).
//!
//! # What it demonstrates
//!
//! - Reading document-wide block state from an [`InlineRule`] via
//!   [`InlineState::root_ext`].
//! - Preventing nested anchors with [`InlineState::in_link`].
//! - Keeping `check` side-effect-free while `run` resolves references and emits
//!   either a `WikiLink` node or literal fallback text.

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId, Text};
use markdown_it::parser::inline::{InlineRule, InlineState};
use markdown_it::reference::ReferenceMap;
use markdown_it::render::{NodeRenderer, RenderContext, Writer, escape_html};

#[derive(Debug)]
pub struct WikiLink {
    pub href: String,
    pub label: String,
}

struct WikiLinkRule;

/// Install the wiki-link rule and its HTML/text renderers.
pub fn install(md: &mut MarkdownIt) {
    md.inline.add_rule::<WikiLinkRule>();
    md.add_renderer::<WikiLink, _>("html", WikiLinkHtmlRenderer);
    md.add_renderer::<WikiLink, _>("text", WikiLinkTextRenderer);
}

fn scan_key(remaining: &str) -> Option<(&str, usize)> {
    let rest = remaining.strip_prefix("@{")?;
    let end = rest.find('}')?;
    let key = &rest[..end];
    if key.is_empty() || key.contains(['\n', '\r', '{', '}']) {
        return None;
    }
    Some((key, 2 + end + 1))
}

impl InlineRule for WikiLinkRule {
    const MARKER: char = '@';

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        let (key, len) = scan_key(state.remaining())?;
        let has_ref = state
            .root_ext()
            .and_then(|ext| ext.get::<ReferenceMap>())
            .is_some_and(|refs| refs.get(key).is_some());
        has_ref.then_some(len)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let (key, len) = scan_key(state.remaining())?;
        let href = state
            .root_ext()?
            .get::<ReferenceMap>()?
            .get(key)?
            .0
            .to_owned();
        let label = key.to_owned();

        // Never emit a nested anchor inside an enclosing Markdown or HTML link.
        let node = if state.in_link() {
            state.document.create_node(Text::new(label))
        } else {
            state.document.create_node(WikiLink { href, label })
        };
        Some((Some(node), len))
    }
}

struct WikiLinkHtmlRenderer;
impl NodeRenderer<WikiLink> for WikiLinkHtmlRenderer {
    fn render(&self, _: &Node, link: &WikiLink, _: &mut RenderContext<'_>, out: &mut Writer) {
        out.write_str("<a class=\"wiki\" href=\"");
        out.write_str(&escape_html(&link.href));
        out.write_str("\">");
        out.write_str(&escape_html(&link.label));
        out.write_str("</a>");
    }
}

struct WikiLinkTextRenderer;
impl NodeRenderer<WikiLink> for WikiLinkTextRenderer {
    fn render(&self, _: &Node, link: &WikiLink, _: &mut RenderContext<'_>, out: &mut Writer) {
        out.write_str(&link.label);
    }
}

#[cfg(test)]
mod tests {
    use markdown_it::presets::Preset;

    use super::*;

    fn parser() -> MarkdownIt {
        let mut md = MarkdownIt::with_preset(Preset::CommonMark);
        install(&mut md);
        md
    }

    #[test]
    fn resolves_document_references_and_skips_unknown_keys() {
        let md = parser();
        let doc = md.parse("[guide]: https://example.test/guide\n\nRead @{guide} or @{missing}.");
        assert_eq!(
            md.render_document(&doc, "html"),
            "<p>Read <a class=\"wiki\" href=\"https://example.test/guide\">guide</a> or @{missing}.</p>\n"
        );
        assert_eq!(
            md.render_document(&doc, "text"),
            "Read guide or @{missing}.\n"
        );
    }

    #[test]
    fn suppresses_nested_anchors_inside_markdown_and_html_links() {
        let md = parser();
        let src = concat!(
            "[guide]: https://example.test/guide\n\n",
            "[outer @{guide}](/outer) ",
            "</a> <a href=\"/raw\">@{guide}</a> ",
            "<a/>@{guide}</a> ",
            "@{guide}",
        );
        assert_eq!(
            md.render(src),
            concat!(
                "<p><a href=\"/outer\">outer guide</a> ",
                "</a> <a href=\"/raw\">guide</a> ",
                "<a/>guide</a> ",
                "<a class=\"wiki\" href=\"https://example.test/guide\">guide</a></p>\n",
            )
        );
    }
}
