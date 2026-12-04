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
        .inline_leaf::<T>(name)
        .marker(marker)
        .parse(parse)
        .render_html(render)
        .finish()
}
