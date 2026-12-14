/// Format-independent options passed to renderers via [`RenderContext::options`](crate::render::RenderContext::options).
///
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RenderOptions {
    /// Emit XHTML-style self-closing tags (`<br />`, `<hr />`, `<img ... />`).
    pub xhtml_out: bool,
    /// Convert soft line breaks (`\n`) in paragraphs into `<br>` tags.
    pub breaks: bool,
    /// Override the CSS class prefix used for fenced code block languages
    /// (defaults to `"language-"` when `None`).
    pub lang_prefix: Option<String>,
}

impl RenderOptions {
    /// Create default rendering options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set whether to emit XHTML-style self-closing tags.
    pub fn with_xhtml_out(mut self, xhtml_out: bool) -> Self {
        self.xhtml_out = xhtml_out;
        self
    }

    /// Set whether soft line breaks render as `<br>` tags.
    pub fn with_breaks(mut self, breaks: bool) -> Self {
        self.breaks = breaks;
        self
    }

    /// Override the CSS class prefix for fenced code block languages.
    pub fn with_lang_prefix(mut self, lang_prefix: impl Into<String>) -> Self {
        self.lang_prefix = Some(lang_prefix.into());
        self
    }

    /// Reset the fenced code block language CSS class prefix to the default
    /// (`"language-"`).
    pub fn without_lang_prefix(mut self) -> Self {
        self.lang_prefix = None;
        self
    }
}
