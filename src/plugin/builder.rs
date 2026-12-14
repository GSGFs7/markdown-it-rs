use super::spec::install_plugins;
use super::{Plugin, PluginSpec};
use crate::MarkdownIt;
use crate::presets::PresetConfig;
use crate::render::RenderOptions;

/// A parser configured with [`MarkdownIt::builder`].
#[derive(Debug)]
pub struct MarkdownItBuilder {
    md: MarkdownIt,
    plugins: Vec<PluginSpec>,
}

impl MarkdownItBuilder {
    /// Start from the markdown-it default preset.
    pub fn new() -> Self {
        Self {
            md: MarkdownIt::new(),
            plugins: Vec::new(),
        }
    }

    /// Start from an empty parser. Equivalent to `.preset(|_: &mut MarkdownIt| {})`.
    pub fn empty() -> Self {
        Self {
            md: MarkdownIt::empty(),
            plugins: Vec::new(),
        }
    }

    /// Replace the base parser with a built-in or custom preset.
    ///
    /// Call this before [`Self::configure`] or [`Self::render_options`], since
    /// it replaces the underlying [`MarkdownIt`] instance.
    pub fn preset(mut self, preset: impl PresetConfig) -> Self {
        self.md = MarkdownIt::with_preset(preset);
        self
    }

    /// Apply an imperative configuration callback to the underlying parser
    /// before queued [`Plugin`]s are installed.
    ///
    /// This is convenient for enabling bundled plugins (such as
    /// `plugins::html::add` or `plugins::extra::tasklist::add`) alongside
    /// declarative [`PluginSpec`] plugins in a single builder chain.
    ///
    /// ```rust
    /// use markdown_it::{MarkdownIt, plugins};
    ///
    /// let md = MarkdownIt::builder()
    ///     .configure(plugins::html::add)
    ///     .configure(plugins::extra::tasklist::add)
    ///     .build();
    /// assert_eq!(md.render("<em>hi</em>"), "<p><em>hi</em></p>\n");
    /// ```
    pub fn configure(mut self, configure: impl FnOnce(&mut MarkdownIt)) -> Self {
        configure(&mut self.md);
        self
    }

    /// Set the default [`RenderOptions`] on the underlying parser.
    pub fn render_options(mut self, options: RenderOptions) -> Self {
        self.md.render_options = options;
        self
    }

    /// Queue a plugin for installation.
    pub fn plugin(mut self, plugin: impl Plugin) -> Self {
        self.plugins.push(plugin.into_spec());
        self
    }

    /// Validate plugin identities, callbacks, dependencies and rule chains,
    /// install all queued plugins, then compile the rule tables and text
    /// scanner before parsing begins.
    ///
    /// # Panics
    ///
    /// Panics on duplicate plugin names, empty names or rule names, missing
    /// callbacks, missing dependencies, dependency cycles, ordering against
    /// already-installed plugins, or invalid low-level rule chains. If anything
    /// fails, no parser is returned.
    pub fn build(mut self) -> MarkdownIt {
        let plugins = self
            .plugins
            .into_iter()
            .flat_map(PluginSpec::expand)
            .collect();
        install_plugins(&mut self.md, plugins);
        self.md
    }
}

impl Default for MarkdownItBuilder {
    fn default() -> Self {
        Self::new()
    }
}
