use std::marker::PhantomData;
use std::sync::Arc;

use crate::MarkdownIt;
use crate::document::NodeValue;
use crate::parser::inline::helpers::emph_pair;
use crate::plugin::PluginSpec;
use crate::plugin::container_context::{ContainerHtml, ContainerText};
use crate::plugin::renderer::{ContainerHtmlRenderer, ContainerTextRenderer, Renderers};
use crate::plugin::spec::{PluginInstallContext, PluginInstaller, RegistrationContext};
use crate::render::{NodeRenderer, RenderContext, Writer};

type ValidatePairFn = fn(&MarkdownIt, &mut RegistrationContext);
type InstallPairFn = fn(&mut MarkdownIt, emph_pair::NodeFactory);

struct PairDelimiterFns {
    validate: ValidatePairFn,
    install: InstallPairFn,
}

/// Builds one emphasis-style inline pair inside a [`PluginSpec`].
///
/// A pair contains parsed inline children, using the same delimiter
/// scanner and matching algorithm as CommonMark emphasis.
/// [`delimiter`](Self::delimiter), [`value`](Self::value) and
/// a renderer ([`html_tag`](Self::html_tag), [`render_html`](Self::render_html),
/// [`render_text`](Self::render_text) or [`render_with`](Self::render_with)) are
/// required before calling [`finish`](Self::finish) (otherwise `finish` panics).
///
/// Delimiter parameters are compile-time constants; the value factory may
/// capture runtime configuration. Installation registers the corresponding
/// low-level `EmphPairScanner` and the configured renderers.
#[must_use = "call finish() to add this pair to its plugin"]
pub struct InlinePairBuilder<T: NodeValue> {
    plugin: PluginSpec,
    rule: Option<String>,
    delimiter: Option<PairDelimiterFns>,
    factory: Option<emph_pair::NodeFactory>,
    payload: PhantomData<fn() -> T>,
    renderers: Renderers,
}

impl<T: NodeValue> InlinePairBuilder<T> {
    pub(in crate::plugin) fn new(plugin: PluginSpec) -> Self {
        Self {
            plugin,
            rule: None,
            delimiter: None,
            factory: None,
            payload: PhantomData,
            renderers: Renderers::default(),
        }
    }

    /// Set an optional local name for this rule (used in diagnostics and
    /// duplicate-rule checks within the owning plugin).
    pub fn name(mut self, rule: impl Into<String>) -> Self {
        self.rule = Some(rule.into());
        self
    }

    /// Set the delimiter, length (1, 2 or 3), and whether it may split words.
    ///
    /// These parameters select the low-level emphasis rule at compile time.
    pub fn delimiter<const MARKER: char, const LENGTH: u8, const SPLIT: bool>(mut self) -> Self {
        assert!(
            (1..=3).contains(&LENGTH),
            "inline pair delimiter length must be 1, 2 or 3"
        );
        self.delimiter = Some(PairDelimiterFns {
            validate: |md, context| {
                context
                    .pairs
                    .entry(MARKER)
                    .or_insert_with(|| emph_pair::registration::<MARKER>(md))
                    .claim(MARKER, LENGTH, SPLIT);
            },
            install: emph_pair::add_with_factory::<MARKER, LENGTH, SPLIT>,
        });
        self
    }

    /// Set the value stored in each pair node.
    pub fn value<F>(mut self, value: F) -> Self
    where
        F: Fn() -> T + Send + Sync + 'static,
    {
        self.factory = Some(Arc::new(move |document| document.create_node(value())));
        self
    }

    /// Register an HTML callback (use [`ContainerHtml::render_children`] for the body).
    pub fn render_html<F>(self, render: F) -> Self
    where
        F: for<'a, 'b> Fn(&T, &mut ContainerHtml<'a, 'b>) + Send + Sync + 'static,
    {
        self.render_with("html", ContainerHtmlRenderer::<F, T, false>::new(render))
    }

    /// Register a plain-text callback (use [`ContainerText::render_children`] for the body).
    pub fn render_text<F>(self, render: F) -> Self
    where
        F: for<'a, 'b> Fn(&T, &mut ContainerText<'a, 'b>) + Send + Sync + 'static,
    {
        self.render_with("text", ContainerTextRenderer::<F, T, false>::new(render))
    }

    /// Wrap the pair's children in HTML `tag`, preserving node attributes.
    ///
    /// # Panics
    ///
    /// Panics if `tag` is not a valid ASCII HTML tag name.
    pub fn html_tag(self, tag: impl Into<String>) -> Self {
        let tag = tag.into();
        crate::plugin::html::validate_tag(&tag);
        self.render_with("html", InlinePairRenderer { tag })
    }

    /// Register a low-level [`NodeRenderer`] for `format`.
    ///
    /// Use [`RenderContext::render_children`] to emit the pair's children.
    pub fn render_with<N: NodeRenderer<T>>(
        mut self,
        format: impl Into<String>,
        renderer: N,
    ) -> Self {
        self.renderers.add::<T, _>(format, renderer);
        self
    }

    /// Allow finishing without registering any [`NodeRenderer`]s.
    ///
    /// Use this for AST-only nodes consumed directly from
    /// [`Document`](crate::document::Document) (for example, in native UI
    /// renderers) that do not target text or HTML output formats.
    pub fn ast_only(mut self) -> Self {
        self.renderers.mark_ast_only();
        self
    }

    /// Add the pair to its owning plugin and resume building that plugin.
    ///
    /// # Panics
    ///
    /// Panics if no delimiter or value factory was configured, or if neither a
    /// renderer nor [`ast_only`](Self::ast_only) was configured.
    #[track_caller]
    pub fn finish(self) -> PluginSpec {
        let Some(delimiter) = self.delimiter else {
            self.plugin
                .missing_setting(self.rule.as_deref(), "inline_pair", "delimiter()");
        };
        let Some(factory) = self.factory else {
            self.plugin
                .missing_setting(self.rule.as_deref(), "inline_pair", "value()");
        };
        let installer = ConfiguredInlinePair {
            rule: self.rule,
            delimiter,
            factory,
        };
        self.renderers.attach(self.plugin, "inline_pair", installer)
    }
}

struct ConfiguredInlinePair {
    rule: Option<String>,
    delimiter: PairDelimiterFns,
    factory: emph_pair::NodeFactory,
}

impl PluginInstaller for ConfiguredInlinePair {
    fn name(&self) -> Option<&str> {
        self.rule.as_deref()
    }

    fn validate(&self) {
        if let Some(rule) = &self.rule {
            assert!(!rule.is_empty(), "inline pair rule name must not be empty");
        }
    }

    fn validate_registration(&self, md: &MarkdownIt, context: &mut RegistrationContext) {
        (self.delimiter.validate)(md, context);
    }

    fn install(self: Box<Self>, md: &mut MarkdownIt, _context: &PluginInstallContext<'_>) {
        (self.delimiter.install)(md, self.factory);
    }
}

struct InlinePairRenderer {
    tag: String,
}

impl<T: NodeValue> NodeRenderer<T> for InlinePairRenderer {
    fn render(
        &self,
        node: &crate::document::Node,
        _value: &T,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        crate::render::write_html_open(output, &self.tag, node.attrs());
        context.render_children(node.id(), output);
        crate::render::write_html_close(output, &self.tag);
    }
}
