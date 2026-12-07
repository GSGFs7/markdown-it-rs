use std::marker::PhantomData;
use std::sync::Arc;

use crate::MarkdownIt;
use crate::document::{Document, NodeId, NodeValue};
use crate::parser::inline::InlineState;
use crate::plugin::renderer::{
    HtmlCallbackRenderer,
    Renderers,
    TextCallbackRenderer,
    WithRenderer,
};
use crate::plugin::spec::{PluginInstallContext, PluginInstaller};
use crate::plugin::{Html, InlinePluginState, PluginSpec};
use crate::render::{NodeRenderer, Writer};

type ParseFn<T> = Arc<dyn Fn(&mut InlinePluginState<'_>) -> Option<T> + Send + Sync + 'static>;

/// Builds one inline leaf inside a [`PluginSpec`].
///
/// A parser and at least one renderer are required before [`finish`](Self::finish).
/// The marker defaults to `'\0'`, which tries matching at every position.
#[must_use = "call finish() to add this leaf to its plugin"]
pub struct InlineLeafBuilder<T: NodeValue, P = (), R = ()> {
    plugin: PluginSpec,
    rule: Option<String>,
    marker: char,
    parse: P,
    render: R,
    renderers: Renderers,
    payload: PhantomData<fn() -> T>,
}

impl<T: NodeValue> InlineLeafBuilder<T> {
    pub(in crate::plugin) fn new(plugin: PluginSpec) -> Self {
        Self {
            plugin,
            rule: None,
            marker: '\0',
            parse: (),
            render: (),
            renderers: Renderers::default(),
            payload: PhantomData,
        }
    }
}

impl<T: NodeValue, P, R> InlineLeafBuilder<T, P, R> {
    /// Set an optional local name for this rule (used in diagnostics and
    /// duplicate-rule checks within the owning plugin).
    pub fn name(mut self, rule: impl Into<String>) -> Self {
        self.rule = Some(rule.into());
        self
    }

    /// Set the character that may start this leaf.
    pub fn marker(mut self, marker: char) -> Self {
        self.marker = marker;
        self
    }

    /// Set the parser. Returning `None` rolls back local consumption and a
    /// successful parse must consume at least one byte.
    ///
    /// The callback may run during boundary probing as well as actual parsing.
    /// Returning `None` only rolls back the local cursor, not external side
    /// effects, so keep the callback free of observable side effects.
    pub fn parse<F>(self, parse: F) -> InlineLeafBuilder<T, F, R>
    where
        F: Fn(&mut InlinePluginState<'_>) -> Option<T> + Send + Sync + 'static,
    {
        InlineLeafBuilder {
            plugin: self.plugin,
            rule: self.rule,
            marker: self.marker,
            parse,
            render: self.render,
            renderers: self.renderers,
            payload: PhantomData,
        }
    }

    /// Register an HTML callback. Text and attribute values are escaped.
    pub fn render_html<F>(self, render: F) -> InlineLeafBuilder<T, P, WithRenderer>
    where
        F: Fn(&T, &mut Html) + Send + Sync + 'static,
    {
        self.render_with("html", HtmlCallbackRenderer::<F, false>(render))
    }

    /// Register a plain-text callback for the `"text"` format.
    ///
    /// Writes directly to [`Writer`] without HTML escaping or added line breaks.
    ///
    /// ```
    /// use markdown_it::MarkdownIt;
    /// use markdown_it::plugin::PluginSpec;
    /// #[derive(Debug)]
    /// struct Emoji;
    /// let emoji = PluginSpec::new("emoji")
    ///     .inline_leaf::<Emoji>()
    ///     .marker(':')
    ///     .parse(|cx| cx.consume(":rocket:").then_some(Emoji))
    ///     .render_html(|_, html| { html.text("🚀"); })
    ///     .render_text(|_, out| out.write_str("[rocket]"))
    ///     .finish();
    /// let md = MarkdownIt::builder().plugin(emoji).build();
    /// let document = md.parse("Go :rocket:!");
    /// assert_eq!(md.render_document(&document, "html"), "<p>Go 🚀!</p>\n");
    /// assert_eq!(md.render_document(&document, "text"), "Go [rocket]!\n");
    /// ```
    pub fn render_text<F>(self, render: F) -> InlineLeafBuilder<T, P, WithRenderer>
    where
        F: Fn(&T, &mut Writer) + Send + Sync + 'static,
    {
        self.render_with("text", TextCallbackRenderer::<F, false>(render))
    }

    /// Register a low-level [`NodeRenderer`] for `format`.
    ///
    /// May be called for multiple formats; see [`crate::plugin`] for override
    /// semantics.
    pub fn render_with<N: NodeRenderer<T>>(
        mut self,
        format: impl Into<String>,
        renderer: N,
    ) -> InlineLeafBuilder<T, P, WithRenderer> {
        self.renderers.add::<T, _>(format, renderer);
        InlineLeafBuilder {
            plugin: self.plugin,
            rule: self.rule,
            marker: self.marker,
            parse: self.parse,
            render: WithRenderer,
            renderers: self.renderers,
            payload: PhantomData,
        }
    }
}

impl<T: NodeValue, P> InlineLeafBuilder<T, P, WithRenderer>
where
    P: Fn(&mut InlinePluginState<'_>) -> Option<T> + Send + Sync + 'static,
{
    /// Add the leaf to its owning plugin and resume building that plugin.
    pub fn finish(self) -> PluginSpec {
        let installer = ConfiguredLeaf::<T> {
            rule: self.rule,
            marker: self.marker,
            parse: Arc::new(self.parse),
        };
        self.plugin.with_installer(self.renderers.attach(installer))
    }
}

struct ConfiguredLeaf<T: NodeValue> {
    rule: Option<String>,
    marker: char,
    parse: ParseFn<T>,
}

impl<T: NodeValue> ConfiguredLeaf<T> {
    fn rule_label(&self) -> &str {
        self.rule.as_deref().unwrap_or("<unnamed>")
    }

    fn parse(&self, source: &str, markdown_it: &MarkdownIt) -> Option<(T, usize)> {
        let mut cx = InlinePluginState::new(source, markdown_it);
        let value = (self.parse)(&mut cx)?;
        let consumed = cx.consumed_bytes();

        assert!(
            consumed > 0,
            "inline plugin rule {:?} succeeded without consuming input",
            self.rule_label()
        );
        debug_assert!(
            source.get(..consumed).is_some(),
            "inline plugin rule {:?} consumed past the source window",
            self.rule_label()
        );

        Some((value, consumed))
    }

    fn run(
        &self,
        document: &mut Document,
        source: &str,
        markdown_it: &MarkdownIt,
    ) -> Option<(NodeId, usize)> {
        let (value, consumed) = self.parse(source, markdown_it)?;
        Some((document.create_node(value), consumed))
    }

    fn check(&self, source: &str, markdown_it: &MarkdownIt) -> Option<usize> {
        self.parse(source, markdown_it)
            .map(|(_, consumed)| consumed)
    }
}

impl<T: NodeValue> PluginInstaller for ConfiguredLeaf<T> {
    fn name(&self) -> Option<&str> {
        self.rule.as_deref()
    }

    fn validate(&self) {
        if let Some(rule) = &self.rule {
            assert!(!rule.is_empty(), "dynamic leaf rule name must not be empty");
        }
    }

    fn install(mut self: Box<Self>, md: &mut MarkdownIt, context: &PluginInstallContext<'_>) {
        let mark = context.inline_rule_mark(self.rule.as_deref());
        self.rule = Some(context.rule_label(self.rule.as_deref()));
        let leaf = Arc::new(*self);

        let run_leaf = Arc::clone(&leaf);
        let run = Arc::new(move |state: &mut InlineState<'_>| {
            let md = state.markdown_it();
            let (source, document) = state.remaining_and_document();
            run_leaf
                .run(document, source, md)
                .map(|(node, len)| (Some(node), len))
        });

        let check_leaf = Arc::clone(&leaf);
        let check = Arc::new(move |state: &mut InlineState<'_>| {
            let md = state.markdown_it();
            check_leaf.check(state.remaining(), md)
        });

        md.inline
            .add_dynamic_rule(mark, leaf.marker, run, check)
            .after_named("text")
            .before_all();
    }
}
