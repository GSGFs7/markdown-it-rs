use std::borrow::Cow;
use std::sync::Arc;

use crate::common::RuleMark;
use crate::common::extset::MarkdownItExtSet;
use crate::common::ruler::Ruler;
use crate::document::{Document, NodeValue, Root, Text, TextSpecial};
use crate::links::{LinkFormatter, MDLinkFormatter};
use crate::parser::block::BlockParser;
use crate::parser::core::{CoreRule, CoreRuleRunner, CoreState, RuleBuilder};
use crate::parser::inline::InlineParser;
use crate::parser::inline::helpers::emph_pair::EmphasisCleanup;
use crate::plugin::MarkdownItBuilder;
use crate::presets::{Preset, PresetConfig};
use crate::render::{
    DebugTreeRenderer,
    HtmlTextRenderer,
    NodeRenderer,
    PlainTextRenderer,
    RenderOptions,
    RendererRegistry,
    TransparentRenderer,
};

/// Main parser struct, created once and reused for parsing multiple documents.
pub struct MarkdownIt {
    /// Block-level tokenizer.
    pub block: BlockParser,

    /// Inline-level tokenizer.
    pub inline: InlineParser,

    /// Link validator and formatter.
    pub link_formatter: Box<dyn LinkFormatter>,

    /// Storage for custom data used in plugins.
    pub ext: MarkdownItExtSet,

    /// Maximum depth of the generated AST, exists to prevent recursion
    /// (if markdown source reaches this depth, deeply nested structures
    /// will be parsed as plain text).
    pub max_nesting: u32,

    /// Maximum allowed indentation for syntax blocks
    /// default i32::MAX, indented code blocks will set this to 4
    pub max_indent: i32,

    /// Default rendering options.
    pub render_options: RenderOptions,

    /// Format-specific renderers for documents.
    pub renderers: RendererRegistry,

    ruler: Ruler<RuleMark, CoreRuleRunner>,
}

impl std::fmt::Debug for MarkdownIt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarkdownIt")
            .field("block", &self.block)
            .field("inline", &self.inline)
            .field("link_formatter", &self.link_formatter)
            .field("ext", &self.ext)
            .field("max_nesting", &self.max_nesting)
            .field("max_indent", &self.max_indent)
            .field("ruler", &self.ruler)
            .field("render_options", &self.render_options)
            .field("renderers", &self.renderers)
            .finish()
    }
}

impl MarkdownIt {
    /// Create a parser using the markdown-it.js default preset.
    ///
    /// Equivalent to [`MarkdownIt::with_preset`]`(`[`Preset::MarkdownItDefault`]`)`
    /// and [`MarkdownIt::default`].
    ///
    /// This preset enables CommonMark syntax plus tables and strikethrough.
    /// Raw HTML, linkification and typographic replacements are disabled.
    ///
    /// # Examples
    ///
    /// ```
    /// use markdown_it::MarkdownIt;
    ///
    /// let md = MarkdownIt::new();
    ///
    /// assert_eq!(
    ///     md.render("**bold** ~~strike~~"),
    ///     "<p><strong>bold</strong> <s>strike</s></p>\n"
    /// );
    /// assert_eq!(
    ///     md.render("<em>escaped</em>"),
    ///     "<p>&lt;em&gt;escaped&lt;/em&gt;</p>\n"
    /// );
    /// ```
    pub fn new() -> Self {
        Self::with_preset(Preset::MarkdownItDefault)
    }

    /// Create a parser with no Markdown syntax installed.
    ///
    /// This still registers the core block and inline parsing rules
    /// (as infrastructure) and it's `html`, `text` and `debug` renderers.
    ///
    /// # Examples
    ///
    /// ```
    /// use markdown_it::{MarkdownIt, plugins::cmark};
    ///
    /// let mut md = MarkdownIt::empty();
    ///
    /// // no heading rule installed
    /// assert_eq!(md.render("# heading"), "# heading\n");
    /// ```
    pub fn empty() -> Self {
        let mut renderers = RendererRegistry::new();
        renderers.add::<Root, _>("html", TransparentRenderer);
        renderers.add::<Text, _>("html", HtmlTextRenderer);
        renderers.add::<TextSpecial, _>("html", HtmlTextRenderer);
        renderers.add::<Root, _>("text", TransparentRenderer);
        renderers.add::<Text, _>("text", PlainTextRenderer);
        renderers.add::<TextSpecial, _>("text", PlainTextRenderer);
        renderers.add::<Root, _>("debug", DebugTreeRenderer);

        let mut md = Self {
            block: BlockParser::new(),
            inline: InlineParser::new(),
            link_formatter: Box::new(MDLinkFormatter),
            ext: MarkdownItExtSet::new(),
            max_nesting: 100,
            max_indent: i32::MAX,
            render_options: RenderOptions::default(),
            renderers,
            ruler: Ruler::new(),
        };

        // infrastructure
        crate::parser::block::add(&mut md);
        crate::parser::inline::add(&mut md);

        md
    }

    /// Create a parser configured with a preset (e.g. `Preset::CommonMark`)
    /// or a custom closure `|md| { ... }`.
    pub fn with_preset(preset: impl PresetConfig) -> Self {
        let mut md = Self::empty();
        preset.configure(&mut md);
        md
    }

    /// Parse Markdown into a document by executing core rules in ruler order.
    ///
    /// NUL is replaced with U+FFFD first, so [`Document::source`] and byte source
    /// maps refer to the normalized text.
    /// Reference links and images share a budget for expanded destination and
    /// title bytes. The limit is the normalized source length or 100,000 bytes,
    /// whichever is greater. A reference that would exceed it is left unresolved.
    ///
    /// At low `max_nesting` values links and images may remain literal; a zero
    /// limit stops block parsing.
    ///
    /// # Panics
    ///
    /// Panics if the normalized input exceeds `u32::MAX` bytes (4 GiB), if a
    /// line's tab-expanded indentation exceeds `i32::MAX` columns, or if the
    /// resulting document exceeds `u32::MAX` nodes.
    pub fn parse(&self, src: &str) -> Document {
        let source: Arc<str> = Arc::from(normalize_input(src).as_ref());
        let mut document = Document::new(Arc::clone(&source), Root::new(Arc::clone(&source)));
        if self.has_rule::<EmphasisCleanup>() {
            document.start_cleanup_tracking();
        }

        #[cfg(feature = "sourcemap")]
        document.node_mut(document.root()).set_srcmap(Some(
            crate::common::sourcemap::SourcePos::new(0, source.len()),
        ));

        let mut state = CoreState::new(&source, self, &mut document);
        for rule in self.ruler.iter() {
            rule.run(&mut state);
        }

        document.trim_unused_tail();
        document
    }

    /// Parse a single inline source string without block wrapping (no `<p>`).
    ///
    /// Executes inline parsing and all non-block core rules (such as emphasis
    /// cleanup, smartquotes, linkify, typographer, and custom transforms).
    /// NUL bytes are replaced with U+FFFD first.
    /// Reference expansion uses the same budget as [`Self::parse`].
    ///
    /// ```
    /// use markdown_it::MarkdownIt;
    ///
    /// let md = MarkdownIt::new();
    /// let doc = md.parse_inline("Hello **world**!");
    /// assert_eq!(md.render_document(&doc, "html"), "Hello <strong>world</strong>!");
    /// ```
    pub fn parse_inline(&self, src: &str) -> Document {
        let source: Arc<str> = Arc::from(normalize_input(src).as_ref());
        let mut document = Document::new(Arc::clone(&source), Root::new(Arc::clone(&source)));
        if self.has_rule::<EmphasisCleanup>() {
            document.start_cleanup_tracking();
        }

        #[cfg(feature = "sourcemap")]
        document.node_mut(document.root()).set_srcmap(Some(
            crate::common::sourcemap::SourcePos::new(0, source.len()),
        ));

        if self.has_rule::<crate::parser::inline::InlineParserRule>() {
            let (content, mapping) = normalize_inline_line_endings(&source);

            let pending =
                document.create_node(crate::parser::pipeline::PendingInline { content, mapping });
            document.push_child(document.root(), pending);
        } else if !source.is_empty() {
            let text = document.create_node(Text::new(source.to_string()));
            document.push_child(document.root(), text);
        }

        let mut state = CoreState::new(&source, self, &mut document);
        for rule in self.ruler.iter() {
            if !rule.is_block_parser() {
                rule.run(&mut state);
            }
        }

        document.trim_unused_tail();
        document
    }

    /// Register or replace a renderer for one payload type and output format.
    pub fn add_renderer<T, R>(&mut self, format: impl Into<String>, renderer: R) -> bool
    where
        T: NodeValue,
        R: NodeRenderer<T>,
    {
        self.renderers.add::<T, R>(format, renderer)
    }

    /// Render a document using the renderers registered for `format`
    /// (built-in: `"html"`, `"text"`, `"debug"`).
    ///
    /// Plugins adding leaf payloads (or custom containers that may be empty)
    /// must register a renderer for each format they intend to support.
    /// Non-empty containers without a renderer transparently render their
    /// children; see [`RendererRegistry::render`] for exact missing-renderer
    /// semantics.
    ///
    /// # Panics
    ///
    /// Panics if a non-transparent node with no children has no renderer for
    /// `format`.
    pub fn render_document(&self, document: &Document, format: &str) -> String {
        self.renderers
            .render(document, format, &self.render_options)
    }

    /// Parse `src` and render it as HTML using [`MarkdownIt::render_options`].
    ///
    /// # Panics
    ///
    /// Panics under the same conditions as [`Self::parse`] or if a leaf node
    /// has no `"html"` renderer.
    pub fn render(&self, src: &str) -> String {
        self.render_document(&self.parse(src), "html")
    }

    /// Parse a single inline source string without block wrapping and render it
    /// as HTML using [`MarkdownIt::render_options`].
    ///
    /// ```
    /// use markdown_it::MarkdownIt;
    ///
    /// let md = MarkdownIt::new();
    /// assert_eq!(md.render_inline("Hello **world**!"), "Hello <strong>world</strong>!");
    /// ```
    ///
    /// # Panics
    ///
    /// Panics if a leaf node has no `"html"` renderer.
    pub fn render_inline(&self, src: &str) -> String {
        self.render_document(&self.parse_inline(src), "html")
    }

    /// Register a new core rule for type `T`, returning a builder to position
    /// it relative to other rules.
    ///
    /// # Panics
    ///
    /// Panics if `T` is already registered, directly or via an alias.
    pub fn add_rule<T: CoreRule + Default>(&mut self) -> RuleBuilder<'_> {
        self.add_rule_instance(T::default())
    }

    /// Register an owned core rule instance, e.g. for rules with runtime
    /// configuration. To replace a rule, remove it first. Named aliases may be
    /// shared for group ordering.
    ///
    /// # Panics
    ///
    /// Panics if `T` is already registered, directly or via an alias.
    pub fn add_rule_instance<T: CoreRule>(&mut self, rule: T) -> RuleBuilder<'_> {
        assert!(
            !self.has_rule::<T>(),
            "core rule type is already registered: {:?}",
            std::any::type_name::<T>()
        );

        let item = self
            .ruler
            .add(RuleMark::of::<T>(), CoreRuleRunner::new(rule));
        for name in T::NAMES {
            item.alias(RuleMark::named(*name));
        }
        RuleBuilder::new(item)
    }

    /// Check whether a rule of type `T` is registered.
    pub fn has_rule<T: CoreRule>(&self) -> bool {
        self.ruler.contains(RuleMark::of::<T>())
    }

    /// Remove the rule of type `T` from the ruler.
    pub fn remove_rule<T: CoreRule>(&mut self) {
        self.ruler.remove(RuleMark::of::<T>());
    }

    /// Start building a parser with high-level plugins.
    ///
    /// Starts from the markdown-it default preset. Use
    /// [`MarkdownItBuilder::empty`] or [`MarkdownItBuilder::preset`]
    /// to choose a different base.
    pub fn builder() -> MarkdownItBuilder {
        MarkdownItBuilder::new()
    }

    /// Register a runtime core rule under an explicit mark. (for plugin API)
    pub(crate) fn add_dynamic_core_rule(
        &mut self,
        mark: RuleMark,
        run: impl Fn(&mut CoreState<'_>) + Send + Sync + 'static,
    ) -> RuleBuilder<'_> {
        assert!(
            !self.ruler.contains(mark.clone()),
            "dynamic core rule mark is already registered: {mark:?}"
        );
        let item = self.ruler.add(mark, CoreRuleRunner::from_fn(run));
        RuleBuilder::new(item)
    }

    /// Force every lazy rule chain and text scanner to compile. (for plugin API)
    pub(crate) fn compile_rules(&self) {
        let _ = self.ruler.iter();
        let _ = self.block.rules();
        let _ = self.inline.rules();
        let _ = self.inline.text_length("", 0, 0);
    }
}

impl Default for MarkdownIt {
    /// Same as [`MarkdownIt::new`]
    fn default() -> Self {
        Self::new()
    }
}

/// Replace NUL with U+FFFD before parsing, matching markdown-it's `normalize`.
pub(crate) fn normalize_input(src: &str) -> Cow<'_, str> {
    if src.contains('\0') {
        Cow::Owned(src.replace('\0', "\u{FFFD}"))
    } else {
        Cow::Borrowed(src)
    }
}

/// Normalize `\r\n` and standalone `\r` to `\n` for direct inline entry points
/// that bypass the block parser's line splitter, preserving line-start byte
/// mappings back into `src` when `sourcemap` is enabled.
pub(crate) fn normalize_inline_line_endings(
    src: &str,
) -> (String, crate::parser::inline::InlineMapping) {
    let bytes = src.as_bytes();
    let Some(first_cr) = memchr::memchr(b'\r', bytes) else {
        #[cfg(feature = "sourcemap")]
        let mapping = vec![(0, 0)];
        #[cfg(not(feature = "sourcemap"))]
        let mapping = crate::parser::inline::InlineMapping;
        return (src.to_owned(), mapping);
    };

    let mut content = String::with_capacity(src.len());
    #[cfg(feature = "sourcemap")]
    let mut mapping = vec![(0, 0)];
    #[cfg(not(feature = "sourcemap"))]
    let mapping = crate::parser::inline::InlineMapping;

    let mut segment_start = 0;
    let mut cursor = first_cr;
    while cursor < bytes.len() {
        content.push_str(&src[segment_start..cursor]);
        content.push('\n');
        cursor += 1;
        if bytes.get(cursor) == Some(&b'\n') {
            cursor += 1;
            #[cfg(feature = "sourcemap")]
            mapping.push((content.len(), cursor));
        }
        segment_start = cursor;
        match memchr::memchr(b'\r', &bytes[segment_start..]) {
            Some(rel) => cursor = segment_start + rel,
            None => break,
        }
    }
    content.push_str(&src[segment_start..]);
    (content, mapping)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::MarkdownIt;
    use crate::common::RuleMark;
    use crate::parser::block::BlockParserRule;
    use crate::parser::inline::TextScanner;
    use crate::plugins::cmark;
    use crate::plugins::cmark::block::paragraph::ParagraphScanner;

    #[test]
    fn new_uses_markdown_it_default_preset() {
        let md = MarkdownIt::new();

        assert_eq!(md.render("~~deleted~~"), "<p><s>deleted</s></p>\n");
        assert_eq!(
            md.render("| a |\n| - |"),
            "<table>\n<thead>\n<tr>\n<th>a</th>\n</tr>\n</thead>\n</table>\n"
        );
        assert_eq!(
            md.render("<em>escaped</em>"),
            "<p>&lt;em&gt;escaped&lt;/em&gt;</p>\n"
        );
    }

    #[test]
    fn default_matches_new() {
        let src = "Hello **world**!";

        assert_eq!(
            MarkdownIt::default().render(src),
            MarkdownIt::new().render(src)
        );
    }

    #[test]
    fn empty_does_not_install_markdown_syntax() {
        let md = MarkdownIt::empty();

        assert_eq!(md.render("# **plain**"), "# **plain**\n");
    }

    #[test]
    fn with_preset_starts_from_empty_parser() {
        let md = MarkdownIt::with_preset(|md: &mut MarkdownIt| cmark::add(md));

        assert_eq!(md.render("~~plain~~"), "<p>~~plain~~</p>\n");
    }

    #[test]
    fn replaces_nul_with_replacement_character() {
        let md = MarkdownIt::with_preset(|md: &mut MarkdownIt| cmark::add(md));

        let html = md.render("abc\0de\0");

        assert_eq!(html, "<p>abc\u{FFFD}de\u{FFFD}</p>\n");
        assert!(!html.contains('\0'));
    }

    #[test]
    fn dynamic_core_rules_register_by_mark_and_follow_ordering() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut md = MarkdownIt::empty();

        let first_seen = Arc::clone(&seen);
        md.add_dynamic_core_rule(RuleMark::named("test::first"), move |_| {
            first_seen.lock().unwrap().push("first");
        })
        .after::<BlockParserRule>();

        let second_seen = Arc::clone(&seen);
        md.add_dynamic_core_rule(RuleMark::named("test::second"), move |_| {
            second_seen.lock().unwrap().push("second");
        })
        .after_named("test::first");

        md.parse("text");

        assert_eq!(*seen.lock().unwrap(), ["first", "second"]);
    }

    #[test]
    #[should_panic(expected = "dynamic core rule mark is already registered")]
    fn dynamic_core_rules_reject_duplicate_marks() {
        let mut md = MarkdownIt::empty();
        let mark = RuleMark::named("test::duplicate");
        md.add_dynamic_core_rule(mark.clone(), |_| {});
        md.add_dynamic_core_rule(mark, |_| {});
    }

    #[test]
    fn rule_presence_can_be_checked_through_a_shared_reference() {
        let md = MarkdownIt::new();
        let md = &md;

        assert!(md.has_rule::<BlockParserRule>());
        assert!(md.block.has_rule::<ParagraphScanner>());
        assert!(md.inline.has_rule::<TextScanner>());
    }

    #[test]
    fn parse_inline_and_render_inline_skip_block_wrapping_and_run_post_inline_rules() {
        let mut md = MarkdownIt::new();
        crate::plugins::extra::smartquotes::add(&mut md);

        assert_eq!(
            md.render_inline("Hello **\"world\"**!"),
            "Hello <strong>\u{201c}world\u{201d}</strong>!"
        );
        assert_eq!(md.render_inline(""), "");
        assert_eq!(md.render_inline("a\0b"), "a\u{FFFD}b");
        assert_eq!(md.render_inline("a  \nb"), "a<br>\nb");
        assert_eq!(md.render_inline("a  \r\nb"), "a<br>\nb");
        assert_eq!(md.render_inline("a  \rb"), "a<br>\nb");

        #[cfg(feature = "sourcemap")]
        {
            let doc = md.parse_inline("a  \r\n**b**");
            let children = doc.children(doc.root());
            let strong = children
                .iter()
                .copied()
                .find(|&id| {
                    doc.node(id)
                        .is::<crate::plugins::cmark::inline::emphasis::Strong>()
                })
                .expect("expected Strong node");
            let (start, end) = doc.node(strong).srcmap().unwrap().get_byte_offsets();
            assert_eq!(&doc.source()[start..end], "**b**");
        }
    }
}
