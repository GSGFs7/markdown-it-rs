use super::*;
use crate::document::NodeValue;

mod block;
mod inline_container;
mod inline_leaf;
mod inline_pair;
mod transform;

#[derive(Debug, PartialEq, Eq)]
struct Word(String);

#[derive(Debug)]
struct Plain;

impl Plain {
    fn plugin() -> PluginSpec {
        configured_leaf("plain", '@', Self::parse, Self::render_html)
    }

    fn parse(cx: &mut InlinePluginState<'_>) -> Option<Self> {
        cx.consume("@plain").then_some(Plain)
    }

    fn render_html(&self, html: &mut Html) {
        html.element("i").text("plain");
    }
}

impl Word {
    fn plugin() -> PluginSpec {
        configured_leaf("word", '@', Self::parse, Self::render_html)
    }

    fn parse(cx: &mut InlinePluginState<'_>) -> Option<Self> {
        let rest = cx.remaining().strip_prefix('@')?;
        let end = rest
            .find(|ch: char| !ch.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let word = cx.remaining_slice(1..end + 1)?.to_owned();
        cx.advance_bytes(end + 1).then_some(Word(word))
    }

    fn render_html(&self, html: &mut Html) {
        html.element("span").class("word").text(&self.0);
    }
}

fn configured_leaf<T, F, R>(name: &str, marker: char, parse: F, render: R) -> PluginSpec
where
    T: NodeValue,
    F: Fn(&mut InlinePluginState<'_>) -> Option<T> + Send + Sync + 'static,
    R: Fn(&T, &mut Html) + Send + Sync + 'static,
{
    PluginSpec::new(name)
        .inline_leaf::<T>()
        .marker(marker)
        .parse(parse)
        .render_html(render)
        .finish()
}

#[test]
fn builder_composes_configure_render_options_and_plugins() {
    use crate::MarkdownIt;
    use crate::plugins::{extra, html};
    use crate::render::RenderOptions;

    let md = MarkdownIt::builder()
        .configure(html::add)
        .configure(extra::mark::add)
        .render_options(
            RenderOptions::new()
                .with_breaks(true)
                .with_lang_prefix("code-"),
        )
        .plugin(Plain::plugin())
        .build();

    assert_eq!(
        md.render("@plain ==hi==\n<span>ok</span>"),
        "<p><i>plain</i> <mark>hi</mark><br>\n<span>ok</span></p>\n"
    );
    assert_eq!(
        md.render("```rust\nfn main() {}\n```"),
        "<pre><code class=\"code-rust\">fn main() {}\n</code></pre>\n"
    );
}
