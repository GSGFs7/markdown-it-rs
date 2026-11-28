//! Paired-span ruby annotation plugin.
//!
//! Matches `[base]{reading}` with [`PairOptions`] from [`markdown_it::plugin`],
//! parses both segments as Markdown inline children, and renders HTML `<ruby>`
//! markup alongside plain text.
//!
//! # What it demonstrates
//!
//! - Importing [`PairOptions`], [`EscapePolicy`], and [`NestingPolicy`] directly
//!   from [`markdown_it::plugin`] without touching internal parser modules.
//! - Composing two [`InlineContainerState::consume_part`](markdown_it::plugin::InlineContainerState::consume_part)
//!   calls so missing second parts roll back cleanly and leave normal links intact.
//! - Balancing nested markers and preserving backslash-escaped delimiters.

use markdown_it::plugin::{EscapePolicy, NestingPolicy, PairOptions, PluginSpec};

#[derive(Debug)]
pub struct Ruby;

pub fn ruby_plugin() -> PluginSpec {
    let base = PairOptions::new("[", "]")
        .escape(EscapePolicy::Backslash)
        .nesting(NestingPolicy::SamePair)
        .allow_empty(false);
    let reading = PairOptions::new("{", "}")
        .escape(EscapePolicy::Backslash)
        .nesting(NestingPolicy::SamePair)
        .allow_empty(false);

    PluginSpec::new("ruby")
        .inline_container::<Ruby>("ruby")
        .marker('[')
        .parse(move |cx| {
            cx.consume_part(&base)?;
            cx.consume_part(&reading)?;
            Some(Ruby)
        })
        .render_html(|_, html| {
            let base = html.render_part(0);
            let reading = html.render_part(1);
            html.element("ruby").raw(base).element("rt").raw(reading);
        })
        .render_text(|_, text| {
            text.render_part(0);
            text.write_str("(");
            text.render_part(1);
            text.write_str(")");
        })
        .finish()
}

#[cfg(test)]
mod tests {
    use markdown_it::MarkdownIt;

    use super::*;

    fn parser() -> MarkdownIt {
        MarkdownIt::builder().plugin(ruby_plugin()).build()
    }

    #[test]
    fn parses_two_markdown_parts_into_ruby_and_plain_text() {
        let md = parser();
        let doc = md.parse("[**漢字**]{*かんじ*}");
        assert_eq!(
            md.render_document(&doc, "html"),
            "<p><ruby><strong>漢字</strong><rt><em>かんじ</em></rt></ruby></p>\n"
        );
        assert_eq!(md.render_document(&doc, "text"), "漢字(かんじ)\n");
    }

    #[test]
    fn missing_reading_rolls_back_so_regular_links_still_match() {
        let md = parser();
        assert_eq!(
            md.render("[regular](/url) [empty]{}"),
            "<p><a href=\"/url\">regular</a> [empty]{}</p>\n"
        );
    }

    #[test]
    fn respects_escaped_and_nested_delimiters() {
        let md = parser();
        assert_eq!(
            md.render(r"[a\[b\]c]{x{y}z}"),
            "<p><ruby>a[b]c<rt>x{y}z</rt></ruby></p>\n"
        );
    }
}
