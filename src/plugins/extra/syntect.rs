//! Syntax highlighting for code blocks using `syntect` (requires the `syntect` feature).
//!
//! Highlights fenced code blocks by their first info-string token (e.g. `` ```rust ``)
//! and renders unknown languages or indented code blocks as plain text. Supports
//! 1-based line highlighting specs in the info string (e.g. `` ```rust {1, 3-5} ``).
//!
//! Defaults to the `InspiredGitHub` theme with inline styles. Use [`set_theme`] /
//! [`available_themes`] to switch themes, and [`set_to_classed`] / [`theme_css`] for
//! stylesheet-based highlighting.
//!
//! During parsing, [`SyntectRule`] replaces each [`CodeBlock`] / [`CodeFence`] node that
//! syntect can highlight with a [`SyntectSnippet`], before HTML renderers such as
//! [`crate::plugins::extra::highlight`] run.
//!
//! ```rust
//! let mut md = markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(&mut md);
//! markdown_it::plugins::extra::syntect::add(&mut md);
//! markdown_it::plugins::extra::syntect::set_theme(&mut md, "base16-ocean.dark");
//!
//! let html = md.render("```rust\nfn main() {}\n```");
//! assert!(html.contains(r#"class="language-rust""#));
//! ```

use std::sync::{Arc, LazyLock, RwLock};

use syntect::easy::HighlightLines;
use syntect::highlighting::Theme;
use syntect::html::{
    ClassStyle,
    IncludeBackground,
    append_highlighted_html_for_styled_line,
    css_for_theme_with_class_style,
    line_tokens_to_classed_spans,
};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;
use two_face::theme::LazyThemeSet;

use crate::MarkdownIt;
use crate::common::utils::{is_js_whitespace, unescape_all};
use crate::document::Node;
use crate::document::edit::EditBatch;
use crate::parser::core::{CoreRule, CoreState};
use crate::plugins::cmark::block::code::CodeBlock;
use crate::plugins::cmark::block::fence::{CodeFence, DEFAULT_LANG_PREFIX};
use crate::render::{NodeRenderer, RenderContext, Writer, write_html_close, write_html_open};

// lazy load themes. it wast a lot of performance
static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static THEME_SET: LazyLock<LazyThemeSet> =
    LazyLock::new(|| LazyThemeSet::from(two_face::theme::extra()));

// --- render ---

/// Rendered HTML produced by the syntect plugin.
///
/// This node will replace parsed code block nodes.
/// Its `html` field is emitted as raw HTML during rendering.
#[derive(Debug)]
pub struct SyntectSnippet {
    /// Highlighted HTML
    pub html: String,
    content: String,
    /// Language of the fenced code block (e.g. `rust`), if any.
    language: Option<String>,
    /// Extra CSS class for the `<code>` element in classed mode (e.g. `syntect-code`).
    code_class: Option<String>,
}

impl SyntectSnippet {
    fn write_code_open(&self, lang_prefix: Option<&str>, output: &mut Writer) {
        let lang_prefix = lang_prefix.unwrap_or(DEFAULT_LANG_PREFIX);
        let language = self.language.as_deref().filter(|lang| !lang.is_empty());
        if self.code_class.is_none() && language.is_none() {
            output.write_str("<code>");
            return;
        }

        output.write_str("<code class=\"");
        if let Some(class) = &self.code_class {
            output.write_escaped_html(class);
            if language.is_some() {
                output.write_char(' ');
            }
        }
        if let Some(language) = language {
            output.write_escaped_html(lang_prefix);
            output.write_escaped_html(language);
        }
        output.write_str("\">");
    }
}

struct SyntectHtmlRenderer;

impl NodeRenderer<SyntectSnippet> for SyntectHtmlRenderer {
    fn render(
        &self,
        _: &Node,
        value: &SyntectSnippet,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        write_html_open(output, "pre", &[]);
        value.write_code_open(context.options().lang_prefix.as_deref(), output);
        output.write_str(&value.html);
        write_html_close(output, "code");
        write_html_close(output, "pre");
    }
}

struct SyntectTextRenderer;

impl NodeRenderer<SyntectSnippet> for SyntectTextRenderer {
    fn render(
        &self,
        _: &Node,
        value: &SyntectSnippet,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        output.write_str(&value.content);
        context.cr(output);
    }
}

// --- setting ---

#[derive(Debug, Clone, Copy)]
enum SyntectMode {
    Inline,
    Classed,
}

#[derive(Debug, Clone)]
struct SyntectSettings {
    theme: String,
    mode: SyntectMode,
    prefix: &'static str,
}

impl Default for SyntectSettings {
    fn default() -> Self {
        Self {
            theme: "InspiredGitHub".to_owned(),
            mode: SyntectMode::Inline,
            prefix: "syntect-",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct HighlightedLines {
    ranges: Vec<(usize, usize)>,
}

impl HighlightedLines {
    // Parse specs like "1, 4-7" into sorted, merged 1-based inclusive line ranges.
    fn parse(spec: &str) -> Self {
        let mut ranges = Vec::new();
        for item in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some((start, end)) = item.split_once('-') {
                if let (Ok(start), Ok(end)) = (start.parse::<usize>(), end.parse::<usize>()) {
                    if start <= end && end > 0 {
                        ranges.push((start.max(1), end));
                    }
                }
            } else if let Ok(line) = item.parse::<usize>() {
                if line > 0 {
                    ranges.push((line, line));
                }
            }
        }

        // in-place double pointer merge
        ranges.sort_unstable_by_key(|&(start, _)| start);
        let mut write = 0;
        for read in 0..ranges.len() {
            let (start, end) = ranges[read];
            if write > 0 && start <= ranges[write - 1].1.saturating_add(1) {
                // (1,3),(4,5) -> (1,5)
                ranges[write - 1].1 = ranges[write - 1].1.max(end);
            } else {
                // Since write <= read, this never overwrites unread ranges
                ranges[write] = (start, end);
                write += 1;
            }
        }
        ranges.truncate(write);

        Self { ranges }
    }

    fn contains(&self, line_no: usize) -> bool {
        let idx = self.ranges.partition_point(|&(start, _)| start <= line_no);
        idx > 0 && line_no <= self.ranges[idx - 1].1
    }
}

struct FenceMeta {
    language: Option<String>,
    // highlight some lines
    // it looks like:
    //
    // ```rust {1, 3-4}
    // fn main() {
    //     print!("Hello world!");
    //     Ok(())
    // }
    // ```
    highlighted_lines: HighlightedLines,
}

struct HighlightOptions<'a> {
    prefix: &'static str,
    highlighted_lines: &'a HighlightedLines,
}

impl FenceMeta {
    // parse "rust{1, 3}rs" -> "{1, 3}"
    fn extract_highlight_spec(info: &str) -> Option<&str> {
        let start = info.find('{')?;
        let rest = &info[start + 1..];
        let end = rest.find('}')?;
        Some(&rest[..end])
    }

    fn parse_fence_meta(data: &CodeFence) -> FenceMeta {
        // ```rust {1,3-5}   <-- CodeFence.info
        let info = unescape_all(&data.info);
        // markdown-it.js splits the fence info with JavaScript's `\s`, so the
        // language token must use the same set as the built-in renderer.
        let trimmed = info.trim_matches(is_js_whitespace);

        let mut parts = trimmed.splitn(2, is_js_whitespace);
        let first_part = parts.next().unwrap_or("");
        let rest_part = parts.next().unwrap_or("");
        let (language, meta_part) = if first_part.starts_with('{') || first_part.is_empty() {
            // not any language provide
            (None, trimmed)
        } else if let Some(highlight_start) = first_part.find('{') {
            // support attached line specs such as ```rust{1, 3}
            (
                Some(first_part[..highlight_start].to_string()),
                &trimmed[highlight_start..],
            )
        } else {
            // language + other mark
            (Some(first_part.to_string()), rest_part)
        };

        let highlighted_lines = Self::extract_highlight_spec(meta_part)
            .map(HighlightedLines::parse)
            .unwrap_or_default();

        FenceMeta {
            language,
            highlighted_lines,
        }
    }
}

// --- behavior ---

/// Replaces code blocks with syntect highlighted HTML.
fn highlight_node(
    code: Option<&CodeBlock>,
    fence: Option<&CodeFence>,
    settings: &SyntectSettings,
) -> Option<SyntectSnippet> {
    let (content, meta) = if let Some(code) = code {
        (
            code.as_str(),
            FenceMeta {
                language: None,
                highlighted_lines: HighlightedLines::default(),
            },
        )
    } else {
        let fence = fence?;
        (fence.as_str(), FenceMeta::parse_fence_meta(fence))
    };
    let ss = &*SYNTAX_SET;
    let syntax = meta
        .language
        .as_deref()
        .and_then(|lang| ss.find_syntax_by_token(lang))
        .unwrap_or_else(|| ss.find_syntax_plain_text());
    let options = HighlightOptions {
        prefix: settings.prefix,
        highlighted_lines: &meta.highlighted_lines,
    };

    let (html, code_class) = match settings.mode {
        SyntectMode::Inline => {
            let theme = resolve_theme(&THEME_SET, settings)
                .unwrap_or_else(|| panic!("unknown syntect theme: {}", settings.theme));
            (
                render_inline_html(content, ss, syntax, theme, &options)?,
                None,
            )
        }
        SyntectMode::Classed => (
            render_classed_html(content, ss, syntax, &options)?,
            Some(format!("{}code", settings.prefix)),
        ),
    };
    Some(SyntectSnippet {
        html,
        content: content.to_owned(),
        language: meta.language,
        code_class,
    })
}

#[derive(Debug, Clone, Default)]
struct SharedSyntectSettings(Arc<RwLock<SyntectSettings>>);

/// Highlights code blocks.
#[derive(Debug, Default)]
pub struct SyntectRule {
    settings: SharedSyntectSettings,
}

impl CoreRule for SyntectRule {
    const NAMES: &'static [&'static str] = &["syntect"];

    fn run(&self, state: &mut CoreState<'_>) {
        let document = &mut *state.document;
        let settings = self.settings.0.read().unwrap().clone();
        let mut edits = EditBatch::new();
        for node in document.subtree(document.root()) {
            if let Some(snippet) = highlight_node(
                node.cast::<CodeBlock>(),
                node.cast::<CodeFence>(),
                &settings,
            ) {
                edits.replace_value(node.id(), snippet);
            }
        }
        edits.commit(document);
    }
}

// --- public method ---

/// Add the syntect highlighting rule.
///
/// The rule will replace [`CodeBlock`] and [`CodeFence`] nodes with syntect rendered HTML snippets.
pub fn add(md: &mut MarkdownIt) {
    let settings = md
        .ext
        .get_or_insert_default::<SharedSyntectSettings>()
        .clone();
    md.add_rule_instance(SyntectRule { settings })
        .after_named("inline")
        .after_named("footnote_tail");
    register_renderers(md);
}

fn register_renderers(md: &mut MarkdownIt) {
    md.add_renderer::<SyntectSnippet, _>("html", SyntectHtmlRenderer);
    md.add_renderer::<SyntectSnippet, _>("text", SyntectTextRenderer);
}

/// Return the names of all built-in themes available to this plugin.
///
/// Includes syntect's defaults plus the extra themes shipped with two-face.
pub fn available_themes() -> Vec<String> {
    let mut themes: Vec<String> = THEME_SET.theme_names().map(str::to_owned).collect();
    themes.sort();
    themes
}

/// Set the theme used for syntax highlighting.
///
/// The name must match one returned by [`available_themes`].
///
/// # Panics
///
/// Rendering or [`theme_css`] panics if the theme is unknown.
pub fn set_theme(md: &mut MarkdownIt, theme: impl Into<String>) {
    update_syntect_settings(md, |settings| settings.theme = theme.into());
}

/// Switch to stylesheet-based highlighting with the default `syntect-` prefix.
///
/// Use [`theme_css`] to generate the corresponding stylesheet.
///
/// ```rust
/// let mut md = markdown_it::MarkdownIt::empty();
/// markdown_it::plugins::cmark::add(&mut md);
/// markdown_it::plugins::extra::syntect::add(&mut md);
/// markdown_it::plugins::extra::syntect::set_to_classed(&mut md);
///
/// assert!(markdown_it::plugins::extra::syntect::theme_css(&md).is_some());
/// ```
pub fn set_to_classed(md: &mut MarkdownIt) {
    set_to_classed_with_prefix(md, "syntect-");
}

/// Switch to stylesheet-based highlighting with a custom class prefix.
pub fn set_to_classed_with_prefix(md: &mut MarkdownIt, prefix: &'static str) {
    update_syntect_settings(md, |settings| {
        settings.mode = SyntectMode::Classed;
        settings.prefix = prefix;
    });
}

/// Set the class prefix used for line highlighting and classed mode.
pub fn set_prefix(md: &mut MarkdownIt, prefix: &'static str) {
    update_syntect_settings(md, |settings| settings.prefix = prefix);
}

/// Generate CSS for selected built-in theme
///
/// # Panics
///
/// Panics if the configured theme not found in built-in themes
pub fn theme_css(md: &MarkdownIt) -> Option<String> {
    let settings = load_syntect_settings(md);
    let theme = resolve_theme(&THEME_SET, &settings)
        .unwrap_or_else(|| panic!("unknown syntect theme: {}", settings.theme));

    match settings.mode {
        SyntectMode::Inline => None,
        SyntectMode::Classed => css_for_theme_with_class_style(
            theme,
            ClassStyle::SpacedPrefixed {
                prefix: settings.prefix,
            },
        )
        .ok(),
    }
}

// --- helper method ---

fn load_syntect_settings(md: &MarkdownIt) -> SyntectSettings {
    md.ext
        .get::<SharedSyntectSettings>()
        .map(|settings| settings.0.read().unwrap().clone())
        .unwrap_or_default()
}

fn update_syntect_settings(md: &mut MarkdownIt, f: impl FnOnce(&mut SyntectSettings)) {
    let settings = md.ext.get_or_insert_default::<SharedSyntectSettings>();
    f(&mut settings.0.write().unwrap());
}

fn resolve_theme<'a>(themes: &'a LazyThemeSet, settings: &SyntectSettings) -> Option<&'a Theme> {
    themes.get(settings.theme.as_str())
}

fn render_inline_html(
    content: &str,
    ss: &SyntaxSet,
    syntax: &SyntaxReference,
    theme: &Theme,
    options: &HighlightOptions<'_>,
) -> Option<String> {
    let mut highlighter = HighlightLines::new(syntax, theme);
    let bg = theme
        .settings
        .background
        .unwrap_or(syntect::highlighting::Color::WHITE);

    let mut html = String::new();

    // it looks like `<span class="syntect-line [syntect-line-highlighted]" style="...">{code}</span>`
    for (idx, line) in LinesWithEndings::from(content).enumerate() {
        let line_no = idx + 1;
        let regions = highlighter.highlight_line(line, ss).ok()?;

        // use syntect process code
        let mut line_html = String::new();
        append_highlighted_html_for_styled_line(
            &regions[..],
            IncludeBackground::IfDifferent(bg),
            &mut line_html,
        )
        .ok()?;

        // splicing HTML
        html.push_str("<span class=\"");
        html.push_str(options.prefix);
        html.push_str("line");
        if options.highlighted_lines.contains(line_no) {
            // mark as highlighted line. you may need to add styles to this class yourself
            html.push(' ');
            html.push_str(options.prefix);
            html.push_str("line-highlighted");
        }
        html.push_str("\">");
        html.push_str(&line_html);
        html.push_str("</span>");
    }

    Some(html)
}

fn render_classed_html(
    content: &str,
    ss: &SyntaxSet,
    syntax: &SyntaxReference,
    options: &HighlightOptions<'_>,
) -> Option<String> {
    let mut parse_state = ParseState::new(syntax);
    let mut scope_stack = ScopeStack::new();

    // splicing HTML
    let mut html = String::new();

    for (idx, line) in LinesWithEndings::from(content).enumerate() {
        let line_no = idx + 1;
        let active_scopes = scope_stack.scopes.clone();

        // it looks like `<span class="syntect-line [syntect-line-highlighted]">`
        html.push_str("<span class=\"");
        html.push_str(options.prefix);
        html.push_str("line");
        if options.highlighted_lines.contains(line_no) {
            html.push(' ');
            html.push_str(options.prefix);
            html.push_str("line-highlighted");
        }
        html.push_str("\">");

        // too complex here

        // reopen the scope
        reopen_scopes(&mut html, &active_scopes, options.prefix);

        // use syntect process the line
        let ops = parse_state.parse_line(line, ss).ok()?;
        let (line_html, _) = line_tokens_to_classed_spans(
            line,
            ops.as_slice(),
            ClassStyle::SpacedPrefixed {
                prefix: options.prefix,
            },
            &mut scope_stack,
        )
        .ok()?;
        html.push_str(&line_html);

        // close all scope <span>
        close_n_spans(&mut html, scope_stack.scopes.len());

        // close the <span> we added
        html.push_str("</span>");
    }

    Some(html)
}

fn reopen_scopes(html: &mut String, scopes: &[Scope], prefix: &'static str) {
    for &scope in scopes {
        html.push_str("<span class=\"");
        push_scope_classes(html, scope, prefix);
        html.push_str("\">");
    }
}

fn close_n_spans(html: &mut String, count: usize) {
    for _ in 0..count {
        html.push_str("</span>");
    }
}

fn push_scope_classes(html: &mut String, scope: Scope, prefix: &'static str) {
    let scope_text = scope.to_string();
    for (idx, atom) in scope_text.split('.').enumerate() {
        if idx != 0 {
            html.push(' ');
        }
        html.push_str(prefix);
        html.push_str(atom);
    }
}

#[cfg(test)]
mod test {
    use super::HighlightedLines;
    use crate::render::RenderOptions;
    use crate::{MarkdownIt, plugins};

    fn parser() -> MarkdownIt {
        let mut md = MarkdownIt::empty();
        plugins::cmark::add(&mut md);
        plugins::extra::syntect::add(&mut md);
        md
    }

    #[test]
    fn render_options_override_syntect_lang_prefix() {
        let md = parser();
        let ast = md.parse("```rust\nfn main() {}\n```");
        let html = md.renderers.render(
            &ast,
            "html",
            &RenderOptions {
                lang_prefix: Some("lang-".into()),
                ..Default::default()
            },
        );

        assert!(html.contains(r#"class="lang-rust""#));
        assert!(!html.contains("language-rust"));
    }

    #[test]
    fn highlights_indented_code_blocks() {
        let html = parser().render("    plain code\n");

        assert!(html.contains(r#"class="syntect-line""#));
    }

    #[test]
    fn highlighted_lines_merges_and_validates_ranges() {
        let lines = HighlightedLines::parse("5, 1-3, 2-4, 0, 0-1, 8-5, abc, 10-, 7-9, 10");

        assert_eq!(lines.ranges, vec![(1, 5), (7, 10)]);
        assert!(!lines.contains(0));
        assert!(lines.contains(1));
        assert!(lines.contains(5));
        assert!(!lines.contains(6));
        assert!(lines.contains(7));
        assert!(lines.contains(10));
        assert!(!lines.contains(11));
    }

    #[test]
    fn highlighted_lines_handles_usize_max_ranges_without_expanding() {
        let max = usize::MAX;
        let spec = format!("1-{max}, {max}-{max}, {}-{}", max - 1, max);
        let lines = HighlightedLines::parse(&spec);

        assert_eq!(lines.ranges, vec![(1, max)]);
        assert!(!lines.contains(0));
        assert!(lines.contains(1));
        assert!(lines.contains(max));
    }

    #[test]
    fn huge_line_highlight_range_renders_safely() {
        let src = format!("```rust {{1-{}}}\nlet a = 1;\nlet b = 2;\n```", usize::MAX);

        let inline_html = parser().render(&src);
        assert_eq!(
            inline_html.matches("syntect-line-highlighted").count(),
            2,
            "inline mode should highlight both lines without expanding the range",
        );

        let mut classed = parser();
        plugins::extra::syntect::set_to_classed(&mut classed);
        let classed_html = classed.render(&src);
        assert_eq!(
            classed_html.matches("syntect-line-highlighted").count(),
            2,
            "classed mode should highlight both lines without expanding the range",
        );
    }

    #[test]
    fn attached_line_spec_with_spaces_highlights_expected_lines() {
        let html = parser().render("```rust{1, 3}\nlet a = 1;\nlet b = 2;\nlet c = 3;\n```");

        assert!(html.contains(r#"<code class="language-rust">"#));
        let highlighted: Vec<_> = html
            .split(r#"<span class="syntect-line"#)
            .skip(1)
            .map(|line| line.starts_with(" syntect-line-highlighted"))
            .collect();
        assert_eq!(highlighted, [true, false, true]);
    }
}
