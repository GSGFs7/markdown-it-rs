//! High-level declarative plugin builders.
//!
//! Assemble syntax rules and AST transforms into a [`PluginSpec`], then install
//! it via [`MarkdownItBuilder::plugin`] (or [`Plugin::install`]):
//!
//! ```rust
//! use markdown_it::MarkdownIt;
//! use markdown_it::plugin::PluginSpec;
//!
//! #[derive(Debug)]
//! struct Badge(&'static str);
//!
//! let badge = PluginSpec::new("badge")
//!     .inline_leaf::<Badge>()
//!     .marker(':')
//!     .parse(|cx| cx.consume(":badge:").then_some(Badge("new")))
//!     .render_html(|badge, html| {
//!         html.element("span").class("badge").text(badge.0);
//!     })
//!     .finish();
//!
//! let md = MarkdownIt::builder().plugin(badge).build();
//! assert_eq!(
//!     md.render(":badge:"),
//!     "<p><span class=\"badge\">new</span></p>\n",
//! );
//! ```
//!
//! ## Rule builders
//!
//! | Method | Use for |
//! | --- | --- |
//! | [`PluginSpec::inline_leaf`] | Self-contained inline syntax without parsed children |
//! | [`PluginSpec::inline_container`] | Inline syntax with one or more parsed Markdown parts |
//! | [`PluginSpec::inline_pair`] | Emphasis-style delimited spans (e.g. `==mark==`) |
//! | [`PluginSpec::block_leaf`] | Line-oriented block syntax without a nested block body |
//! | [`PluginSpec::block_container`] | Fenced block syntax with a nested block body |
//! | [`PluginSpec::transform`] | Document rewrites running after inline parsing |
//!
//! ## Key semantics
//!
//! - **Paired spans**: Use [`PairOptions`] (with [`EscapePolicy`] / [`NestingPolicy`])
//!   for custom delimiters like `{{...}}` or `[[...]]`—literal body in
//!   [`InlinePluginState`], parsed Markdown body in [`InlineContainerState`].
//! - **Naming & ordering**: Syntax rules are unnamed by default and may set an
//!   optional local name via `.name(...)` for diagnostics; explicit rule names
//!   (including transforms) are unique per plugin (merged when
//!   [`PluginSpec::with`] shares the parent name). Order plugins with
//!   [`PluginSpec::before`]/[`after`](PluginSpec::after); only transforms expose
//!   low-level ordering marks ([`transform_rule_mark`], [`transform_plugin_mark`]).
//! - **Renderers**: Registered per `(payload type, format)` via `.render_html`,
//!   `.render_text`, `.html_tag`, or low-level `.render_with`; the last
//!   registration wins (matching [`MarkdownIt::add_renderer`](crate::MarkdownIt::add_renderer)).
//!   Use a newtype when different plugins need distinct rendering.

mod block;
mod builder;
mod container_context;
mod html;
mod identity;
mod inline;
mod renderer;
mod spec;
mod transform;

pub use self::block::{
    BlockContainerBuilder,
    BlockContainerParse,
    BlockContainerState,
    BlockLeafBuilder,
    BlockPluginState,
};
pub use self::builder::MarkdownItBuilder;
pub use self::container_context::{ContainerHtml, ContainerText};
pub use self::html::{Html, HtmlElement};
pub use self::inline::{
    EscapePolicy,
    InlineContainerBuilder,
    InlineContainerPart,
    InlineContainerState,
    InlineLeafBuilder,
    InlinePairBuilder,
    InlinePluginState,
    NestingPolicy,
    PairDelimiter,
    PairMatch,
    PairOptions,
};
pub use self::renderer::WithRenderer;
pub use self::spec::PluginSpec;
pub use self::transform::{transform_plugin_mark, transform_rule_mark};

/// A plugin that can be queued on a [`MarkdownItBuilder`].
///
/// Most implementations should be built from [`PluginSpec`]. Implement this
/// trait manually when a plugin needs custom installation code, typically by
/// returning [`PluginSpec::custom`].
pub trait Plugin {
    /// Convert this value into its installation specification.
    fn into_spec(self) -> PluginSpec;

    /// Install this plugin directly into an existing parser.
    ///
    /// This delegates to [`PluginSpec::install`], including its validation and
    /// final rule-chain compilation behavior.
    fn install(self, md: &mut crate::MarkdownIt)
    where
        Self: Sized,
    {
        self.into_spec().install(md);
    }
}

#[cfg(test)]
mod tests;
