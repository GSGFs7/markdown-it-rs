//! Unified explicit markup block dispatcher (`.. ...`):
//! directives, explicit hyperlink targets, and comments.

use std::fmt;

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::block::{BlockRule, BlockState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::grid_table::{Table, TableBody, TableCaption, TableCell, TableHead, TableRow};
use super::line_block::{LineBlock, LineBlockLine};
use super::list::{BulletList, ListItem};
use super::literal_or_quote::{BlockquoteAttribution, strip_attribution_prefix};
use super::transition::TransitionScanner;
use crate::options::{
    DirectiveData,
    DirectiveRegistry,
    DirectiveRenderFn,
    DynamicRoleMap,
    RstOptions,
    SubstitutionDef,
    SubstitutionMap,
    TargetMap,
    slugify,
};
use crate::render_util::{PlainTextBlockRenderer, write_close_tag, write_escaped, write_open_tag};

/// AST node for a `.rst` block directive (`.. name:: args`).
pub struct Directive {
    pub data: DirectiveData,
    custom_renderer: Option<DirectiveRenderFn>,
}

impl fmt::Debug for Directive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Directive")
            .field("data", &self.data)
            .field("has_custom_renderer", &self.custom_renderer.is_some())
            .finish()
    }
}

const ADMONITIONS: &[(&str, &str)] = &[
    ("attention", "Attention"),
    ("caution", "Caution"),
    ("danger", "Danger"),
    ("error", "Error"),
    ("hint", "Hint"),
    ("important", "Important"),
    ("note", "Note"),
    ("tip", "Tip"),
    ("warning", "Warning"),
];

/// A `.rst` footnote or citation definition (`.. [1] ...`, `.. [CIT] ...`).
#[derive(Debug, Clone)]
pub struct FootnoteDef {
    pub raw_label: String,
    pub id: String,
    pub label: String,
    pub is_citation: bool,
}

/// A `.rst` `.. parsed-literal::` block (`<pre class="literal-block">` with parsed inline children).
#[derive(Debug, Clone)]
pub struct ParsedLiteral;

/// Marker node for an internal or chained target (`.. _name:`), resolved in `core::directives`.
#[derive(Debug, Clone)]
pub struct TargetAnchor {
    pub name: String,
}

/// Marker node for `.. class:: foo bar` applied to the next sibling block in `core::directives`.
#[derive(Debug, Clone)]
pub struct PendingClass {
    pub classes: String,
}

/// Marker node for `.. default-role:: [role]` applied to subsequent default roles in `core::directives`.
#[derive(Debug, Clone)]
pub struct DefaultRoleSwitch {
    pub role: Option<String>,
}

fn is_raw_body_directive(name: &str) -> bool {
    matches!(
        name,
        "code" | "code-block" | "sourcecode" | "raw" | "math" | "csv-table"
    )
}

fn parse_html_px_dimension(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    let digits = trimmed.strip_suffix("px").unwrap_or(trimmed).trim();
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

pub(crate) fn render_image_html(
    output: &mut Writer,
    src: &str,
    options: &[(String, String)],
    default_alt: &str,
    node_attrs: &[(String, String)],
    context: &RenderContext<'_>,
) {
    let find_opt = |key: &str| {
        options
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
    };

    let alt = find_opt("alt").unwrap_or(default_alt);
    let target = find_opt("target").map(|raw| {
        if let Some(ref_name) = raw.strip_suffix('_') {
            let trimmed_name = ref_name
                .strip_prefix('`')
                .and_then(|s| s.strip_suffix('`'))
                .unwrap_or(ref_name);
            if let Some(root) = context
                .document()
                .value::<markdown_it::document::Root>(context.document().root())
                && let Some(targets) = root.ext.get::<TargetMap>()
                && let Some(resolved) = targets.resolve(trimmed_name)
            {
                return resolved.to_owned();
            }
        }
        raw.to_owned()
    });

    if let Some(href) = &target {
        output.write_str("<a href=\"");
        write_escaped(output, href);
        output.write_str("\">");
    }

    let align_class = find_opt("align").map(|a| format!("align-{}", a.to_ascii_lowercase()));

    let mut styles = Vec::new();
    let mut width_attr = None;
    let mut height_attr = None;
    if let Some(width) = find_opt("width") {
        if let Some(px) = parse_html_px_dimension(width) {
            width_attr = Some(px);
        } else {
            styles.push(format!("width: {width};"));
        }
    }
    if let Some(height) = find_opt("height") {
        if let Some(px) = parse_html_px_dimension(height) {
            height_attr = Some(px);
        } else {
            styles.push(format!("height: {height};"));
        }
    }

    let mut merged_classes: Vec<&str> = Vec::new();
    if let Some(ref align) = align_class {
        merged_classes.push(align.as_str());
    }
    for (k, v) in node_attrs {
        if k == "class" && !v.trim().is_empty() {
            merged_classes.push(v.trim());
        }
    }

    output.write_str("<img src=\"");
    write_escaped(output, src);
    output.write_str("\" alt=\"");
    write_escaped(output, alt);
    output.write_char('"');
    if !merged_classes.is_empty() {
        output.write_str(" class=\"");
        write_escaped(output, &merged_classes.join(" "));
        output.write_char('"');
    }
    if let Some(w) = width_attr {
        output.write_str(" width=\"");
        write_escaped(output, w);
        output.write_char('"');
    }
    if let Some(h) = height_attr {
        output.write_str(" height=\"");
        write_escaped(output, h);
        output.write_char('"');
    }
    if !styles.is_empty() {
        output.write_str(" style=\"");
        write_escaped(output, &styles.join(" "));
        output.write_char('"');
    }
    for (k, v) in node_attrs {
        if !matches!(
            k.as_str(),
            "src" | "alt" | "width" | "height" | "style" | "class"
        ) {
            output.write_char(' ');
            output.write_str(k);
            output.write_str("=\"");
            write_escaped(output, v);
            output.write_char('"');
        }
    }
    if context.options().xhtml_out {
        output.write_str(" />");
    } else {
        output.write_char('>');
    }

    if target.is_some() {
        output.write_str("</a>");
    }
}

struct DirectiveHtmlRenderer;

impl NodeRenderer<Directive> for DirectiveHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        directive: &Directive,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        if let Some(custom) = &directive.custom_renderer {
            custom(&directive.data, node, context, output);
            return;
        }

        let name = directive.data.name.as_str();
        if let Some(&(_, default_title)) = ADMONITIONS.iter().find(|&&(k, _)| k == name) {
            render_admonition(node, name, default_title, context, output);
            return;
        }

        match name {
            "admonition" => {
                let title = if directive.data.argument.is_empty() {
                    "Admonition"
                } else {
                    directive.data.argument.as_str()
                };
                render_admonition(node, "admonition", title, context, output);
            }
            "code" | "code-block" | "sourcecode" => {
                context.cr(output);
                output.write_str("<pre><code");
                let lang = directive.data.argument.trim();
                if !lang.is_empty() {
                    let prefix = context
                        .options()
                        .lang_prefix
                        .as_deref()
                        .unwrap_or("language-");
                    output.write_str(" class=\"");
                    write_escaped(output, prefix);
                    write_escaped(output, lang);
                    output.write_char('"');
                }
                output.write_char('>');
                if let Some(body) = &directive.data.raw_body {
                    write_escaped(output, body);
                }
                output.write_str("</code></pre>");
                context.cr(output);
            }
            "raw" => {
                if directive.data.argument.eq_ignore_ascii_case("html")
                    && let Some(body) = &directive.data.raw_body
                {
                    context.cr(output);
                    output.write_str(body);
                    context.cr(output);
                }
            }
            "math" => {
                context.cr(output);
                write_open_tag(output, "div", node.attrs(), &[("class", "rst-math")]);
                if let Some(body) = &directive.data.raw_body {
                    write_escaped(output, body);
                }
                write_close_tag(output, "div");
                context.cr(output);
            }
            "image" => {
                context.cr(output);
                let src = directive.data.argument.trim();
                render_image_html(
                    output,
                    src,
                    &directive.data.options,
                    src,
                    node.attrs(),
                    context,
                );
                context.cr(output);
            }
            "figure" => {
                context.cr(output);
                let align_class = directive
                    .data
                    .options
                    .iter()
                    .find(|(k, _)| k == "align")
                    .map(|(_, v)| v.trim())
                    .filter(|v| !v.is_empty())
                    .map(|a| format!("align-{}", a.to_ascii_lowercase()));
                let extra: Vec<(&str, &str)> = align_class
                    .as_deref()
                    .map(|c| vec![("class", c)])
                    .unwrap_or_default();
                write_open_tag(output, "figure", node.attrs(), &extra);
                context.cr(output);
                let img_opts: Vec<(String, String)> = directive
                    .data
                    .options
                    .iter()
                    .filter(|(k, _)| k != "align")
                    .cloned()
                    .collect();
                let src = directive.data.argument.trim();
                render_image_html(
                    output,
                    src,
                    &img_opts,
                    src,
                    &[],
                    context,
                );
                context.cr(output);
                if !node.children().is_empty() {
                    output.write_str("<figcaption>");
                    context.cr(output);
                    context.render_children(node.id(), output);
                    output.write_str("</figcaption>");
                    context.cr(output);
                }
                write_close_tag(output, "figure");
                context.cr(output);
            }
            "contents" => {
                context.cr(output);
                let is_local = directive.data.options.iter().any(|(k, _)| k == "local");
                let class = if is_local {
                    "contents local"
                } else {
                    "contents"
                };
                write_open_tag(output, "nav", node.attrs(), &[("class", class)]);
                context.cr(output);
                let title = if !directive.data.argument.is_empty() {
                    Some(directive.data.argument.as_str())
                } else if !is_local {
                    Some("Contents")
                } else {
                    None
                };
                if let Some(title) = title {
                    output.write_str("<p class=\"topic-title\">");
                    write_escaped(output, title);
                    output.write_str("</p>");
                    context.cr(output);
                }
                context.render_children(node.id(), output);
                write_close_tag(output, "nav");
                context.cr(output);
            }
            "rubric" => {
                context.cr(output);
                write_open_tag(output, "p", node.attrs(), &[("class", "rubric")]);
                context.render_children(node.id(), output);
                write_close_tag(output, "p");
                context.cr(output);
            }
            "epigraph" | "highlights" | "pull-quote" => {
                context.cr(output);
                write_open_tag(output, "blockquote", node.attrs(), &[("class", name)]);
                context.cr(output);
                context.render_children(node.id(), output);
                write_close_tag(output, "blockquote");
                context.cr(output);
            }
            "compound" => {
                context.cr(output);
                write_open_tag(output, "div", node.attrs(), &[("class", "compound")]);
                context.cr(output);
                context.render_children(node.id(), output);
                write_close_tag(output, "div");
                context.cr(output);
            }
            "container" => {
                let classes = directive.data.argument.trim();
                let class = if classes.is_empty() {
                    "docutils container".to_owned()
                } else {
                    format!("docutils container {classes}")
                };
                context.cr(output);
                write_open_tag(output, "div", node.attrs(), &[("class", &class)]);
                context.cr(output);
                context.render_children(node.id(), output);
                write_close_tag(output, "div");
                context.cr(output);
            }
            "topic" | "sidebar" => {
                let kind = name;
                context.cr(output);
                write_open_tag(output, "aside", node.attrs(), &[("class", kind)]);
                context.cr(output);
                if !directive.data.argument.is_empty() {
                    let title_class = format!("{kind}-title");
                    output.write_str("<p class=\"");
                    output.write_str(&title_class);
                    output.write_str("\">");
                    write_escaped(output, &directive.data.argument);
                    output.write_str("</p>");
                    context.cr(output);
                }
                if kind == "sidebar"
                    && let Some((_, subtitle)) =
                        directive.data.options.iter().find(|(k, _)| k == "subtitle")
                    && !subtitle.is_empty()
                {
                    output.write_str("<p class=\"sidebar-subtitle\">");
                    write_escaped(output, subtitle);
                    output.write_str("</p>");
                    context.cr(output);
                }
                context.render_children(node.id(), output);
                write_close_tag(output, "aside");
                context.cr(output);
            }
            // Graceful fallback for unknown / Sphinx directives: preserve body!
            _ => {
                let class = format!("rst-directive rst-directive-{}", sanitize_class(name));
                context.cr(output);
                write_open_tag(output, "div", node.attrs(), &[("class", &class)]);
                if !directive.data.argument.is_empty() {
                    context.cr(output);
                    output.write_str("<p class=\"rst-directive-title\">");
                    write_escaped(output, &directive.data.argument);
                    output.write_str("</p>");
                }
                if !node.children().is_empty() {
                    context.cr(output);
                    context.render_children(node.id(), output);
                }
                write_close_tag(output, "div");
                context.cr(output);
            }
        }
    }
}

fn render_admonition(
    node: &Node,
    kind: &str,
    title: &str,
    context: &mut RenderContext<'_>,
    output: &mut Writer,
) {
    let class = if kind == "admonition" {
        "admonition".to_owned()
    } else {
        format!("admonition {kind}")
    };
    context.cr(output);
    write_open_tag(output, "div", node.attrs(), &[("class", &class)]);
    context.cr(output);
    output.write_str("<p class=\"admonition-title\">");
    write_escaped(output, title);
    output.write_str("</p>");
    context.cr(output);
    context.render_children(node.id(), output);
    write_close_tag(output, "div");
    context.cr(output);
}

fn sanitize_class(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// Block rule for all `.. ` explicit markup blocks.
pub struct ExplicitMarkupScanner;

fn is_explicit_start(line: &str) -> bool {
    line == ".."
        || line.starts_with(".. ")
        || line.starts_with("..\t")
        || line.starts_with("__ ")
        || line.starts_with("__\t")
}

/// Collect the indented block belonging to an explicit markup block starting at `start`.
/// Returns `(consumed_lines, content_end_excluding_trailing_blanks)`.
fn scan_explicit_extent(state: &BlockState<'_>, start: usize) -> (usize, usize) {
    let mut line = start + 1;
    let mut last_non_empty = start + 1;
    while line < state.line_max() {
        if state.is_empty(line) {
            line += 1;
            continue;
        }
        if state.line_indent(line) <= 0 {
            break;
        }
        line += 1;
        last_non_empty = line;
    }
    (last_non_empty - start, last_non_empty)
}

/// Parse `.. name:: [argument]` header from the trimmed first line.
fn parse_directive_header(first_line: &str) -> Option<(String, String)> {
    let rest = first_line.strip_prefix("..")?.trim_start();
    let sep = rest.find("::")?;
    let name = &rest[..sep];
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | ':'))
    {
        return None;
    }
    let after = &rest[sep + 2..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    Some((name.to_ascii_lowercase(), after.trim().to_owned()))
}

/// Parse `.. [label] [body]` footnote or citation definitions, returning
/// `(raw_label, prefix_bytes_in_first_line)`.
fn parse_footnote_definition(first_line: &str) -> Option<(String, usize)> {
    let after_dots = first_line.strip_prefix("..")?;
    let ws1 = after_dots
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    if ws1 == 0 {
        return None;
    }
    let after_ws1 = &after_dots[ws1..];
    let after_open = after_ws1.strip_prefix('[')?;
    let close = after_open.find(']')?;
    let label = &after_open[..close];
    if label.is_empty() || label.contains(char::is_whitespace) {
        return None;
    }
    let after_close = &after_open[close + 1..];
    if !after_close.is_empty() && !after_close.starts_with([' ', '\t']) {
        return None;
    }
    let ws2 = after_close
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    let prefix_bytes = 2 + ws1 + 1 + close + 1 + ws2;
    Some((label.to_owned(), prefix_bytes))
}

/// Parse `.. role:: custom(base)` or `.. role:: custom`.
fn parse_role_definition(arg: &str) -> Option<(String, String)> {
    let trimmed = arg.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(open) = trimmed.find('(')
        && let Some(close) = trimmed.rfind(')')
        && close > open
    {
        let name = trimmed[..open].trim();
        let base = trimmed[open + 1..close].trim();
        if !name.is_empty() && !base.is_empty() {
            return Some((name.to_ascii_lowercase(), base.to_ascii_lowercase()));
        }
        return None;
    }
    Some((trimmed.to_ascii_lowercase(), trimmed.to_ascii_lowercase()))
}

/// Parse `.. |name| directive:: [argument]` substitution definitions.
fn parse_substitution_header(first_line: &str) -> Option<(String, String, String)> {
    let rest = first_line.strip_prefix("..")?.trim_start();
    let after_open = rest.strip_prefix('|')?;
    let close = after_open.find('|')?;
    let name = after_open[..close].trim();
    if name.is_empty() {
        return None;
    }
    let after_pipe = after_open[close + 1..].trim_start();
    let sep = after_pipe.find("::")?;
    let directive = after_pipe[..sep].trim();
    if directive.is_empty()
        || !directive
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return None;
    }
    let after_sep = &after_pipe[sep + 2..];
    if !after_sep.is_empty() && !after_sep.starts_with([' ', '\t']) {
        return None;
    }
    Some((
        name.to_owned(),
        directive.to_ascii_lowercase(),
        after_sep.trim().to_owned(),
    ))
}

fn parse_unicode_codepoint(token: &str) -> Option<char> {
    let code = if let Some(hex) = token
        .strip_prefix("U+")
        .or_else(|| token.strip_prefix("u+"))
        .or_else(|| token.strip_prefix("0x"))
        .or_else(|| token.strip_prefix("0X"))
        .or_else(|| token.strip_prefix('x'))
        .or_else(|| token.strip_prefix('X'))
    {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()?
    } else if let Some(inner) = token.strip_prefix("&#").and_then(|s| s.strip_suffix(';')) {
        if let Some(hex) = inner.strip_prefix('x').or_else(|| inner.strip_prefix('X')) {
            if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u32::from_str_radix(hex, 16).ok()?
        } else if !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_digit()) {
            inner.parse::<u32>().ok()?
        } else {
            return None;
        }
    } else if !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit()) {
        token.parse::<u32>().ok()?
    } else {
        return None;
    };
    char::from_u32(code)
}

fn eval_unicode_substitution(raw: &str) -> String {
    // Strip trailing `.. comment` per Docutils unicode directive rules.
    let mut out = String::new();
    let mut prev_literal = false;
    for token in raw.split_whitespace() {
        if token == ".." {
            break;
        }
        if let Some(ch) = parse_unicode_codepoint(token) {
            out.push(ch);
            prev_literal = false;
        } else {
            if prev_literal {
                out.push(' ');
            }
            out.push_str(token);
            prev_literal = true;
        }
    }
    out
}

/// Parse an anonymous hyperlink target (`.. __: url` or shorthand `__ url`).
fn parse_anonymous_target(first_line: &str) -> Option<String> {
    if let Some(rest) = first_line.strip_prefix("__")
        && (rest.starts_with(' ') || rest.starts_with('\t'))
    {
        return Some(rest.trim().to_owned());
    }
    let rest = first_line.strip_prefix("..")?.trim_start();
    let after = rest.strip_prefix("__:")?;
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    Some(after.trim().to_owned())
}

/// Parse `.. _name: url` or `` .. _`phrase name`: url ``.
fn parse_hyperlink_target(first_line: &str) -> Option<(String, String)> {
    let rest = first_line.strip_prefix("..")?.trim_start();
    let after_underscore = rest.strip_prefix('_')?;
    if let Some(quoted) = after_underscore.strip_prefix('`') {
        let close = quoted.find("`:")?;
        let name = quoted[..close].trim().to_owned();
        let url = quoted[close + 2..].trim().to_owned();
        if name.is_empty() {
            return None;
        }
        return Some((name, url));
    }

    let colon = after_underscore.find(':')?;
    let name = after_underscore[..colon].trim().to_owned();
    let url = after_underscore[colon + 1..].trim().to_owned();
    if name.is_empty() {
        return None;
    }
    Some((name, url))
}

fn parse_option_line(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix(':')?;
    let end = rest.find(':')?;
    let key = rest[..end].trim();
    if key.is_empty() {
        return None;
    }
    let value = rest[end + 1..].trim();
    Some((key.to_ascii_lowercase(), value.to_owned()))
}

impl BlockRule for ExplicitMarkupScanner {
    const MARKERS: &'static [char] = &['.', '_'];
    const NAMES: &'static [&'static str] = &["rst_explicit"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        if state.line_indent(state.line()) != 0 {
            return None;
        }
        is_explicit_start(state.get_line(state.line())).then_some(())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        if state.line_indent(state.line()) != 0 {
            return None;
        }
        let start = state.line();
        let first_line = state.get_line(start).trim_end().to_owned();
        if !is_explicit_start(&first_line) {
            return None;
        }

        let (consumed, end) = scan_explicit_extent(state, start);

        // Clear any pending target chain if a non-target explicit block starts OR
        // any non-empty block intervened since the previous empty target line.
        let is_target_line = parse_anonymous_target(&first_line).is_some()
            || parse_hyperlink_target(&first_line).is_some();
        let chain_broken = state
            .root_ext()
            .get::<TargetMap>()
            .and_then(TargetMap::pending_chain_end_line)
            .is_some_and(|prev_end| {
                !is_target_line
                    || prev_end > start
                    || (prev_end..start).any(|line| !state.is_empty(line))
            });
        if chain_broken && let Some(targets) = state.root_ext_mut().get_mut::<TargetMap>() {
            targets.clear_pending_chain();
        }

        // 0a. Footnote or citation definition: `.. [1] ...`, `.. [#] ...`, `.. [CIT] ...`
        if let Some((raw_label, prefix_bytes)) = parse_footnote_definition(&first_line) {
            let min_cont_indent = (start + 1..end)
                .filter(|&line| !state.is_empty(line))
                .map(|line| state.line_indent(line).max(0) as usize)
                .min()
                .unwrap_or(3);
            let body_indent = state.block_indent().saturating_add(min_cont_indent);
            let node = state.document.create_node(FootnoteDef {
                raw_label,
                id: String::new(),
                label: String::new(),
                is_citation: false,
            });
            let _ = state.tokenize_nested_range_with_prefix(
                node,
                start..end,
                body_indent,
                |line, _| (line == start).then_some(prefix_bytes),
            );
            return Some((Some(node), consumed));
        }

        // 0b. Substitution definition: `.. |name| replace:: / unicode:: / image::`
        if let Some((name, sub_dir, mut arg)) = parse_substitution_header(&first_line) {
            let def = match sub_dir.as_str() {
                "replace" => {
                    for line in start + 1..end {
                        let piece = state.get_line(line).trim();
                        if !piece.is_empty() {
                            if !arg.is_empty() {
                                arg.push(' ');
                            }
                            arg.push_str(piece);
                        }
                    }
                    Some(SubstitutionDef::Replace(arg))
                }
                "unicode" => {
                    let mut cursor = start + 1;
                    let mut ltrim = false;
                    let mut rtrim = false;
                    while cursor < end && !state.is_empty(cursor) {
                        if let Some((opt_key, _)) =
                            parse_option_line(state.get_line(cursor).trim_end())
                        {
                            match opt_key.as_str() {
                                "trim" => {
                                    ltrim = true;
                                    rtrim = true;
                                }
                                "ltrim" => ltrim = true,
                                "rtrim" => rtrim = true,
                                _ => {}
                            }
                            cursor += 1;
                        } else {
                            break;
                        }
                    }
                    for line in cursor..end {
                        let piece = state.get_line(line).trim();
                        if !piece.is_empty() {
                            if !arg.is_empty() {
                                arg.push(' ');
                            }
                            arg.push_str(piece);
                        }
                    }
                    Some(SubstitutionDef::Unicode {
                        text: eval_unicode_substitution(&arg),
                        ltrim,
                        rtrim,
                    })
                }
                "image" => {
                    let mut cursor = start + 1;
                    let mut options = Vec::new();
                    while cursor < end && !state.is_empty(cursor) {
                        if let Some(opt) = parse_option_line(state.get_line(cursor).trim_end()) {
                            options.push(opt);
                            cursor += 1;
                        } else {
                            break;
                        }
                    }
                    Some(SubstitutionDef::Image {
                        src: arg.trim().to_owned(),
                        options,
                        default_alt: name.clone(),
                    })
                }
                _ => None,
            };
            if let Some(def) = def {
                state
                    .root_ext_mut()
                    .get_or_insert_default::<SubstitutionMap>()
                    .define(&name, def);
            }
            return Some((None, consumed));
        }

        // 1. Directive: `.. name:: [argument]`
        if let Some((name, argument)) = parse_directive_header(&first_line) {
            let mut cursor = start + 1;
            let mut options = Vec::new();
            while cursor < end && !state.is_empty(cursor) {
                if let Some(opt) = parse_option_line(state.get_line(cursor).trim_end()) {
                    options.push(opt);
                    cursor += 1;
                } else {
                    break;
                }
            }
            while cursor < end && state.is_empty(cursor) {
                cursor += 1;
            }

            let min_indent = (cursor..end)
                .filter(|&line| !state.is_empty(line))
                .map(|line| state.line_indent(line).max(0) as usize)
                .min()
                .unwrap_or(0);
            let body_indent = state.block_indent().saturating_add(min_indent);

            let custom_renderer = state
                .markdown_it()
                .ext
                .get::<DirectiveRegistry>()
                .and_then(|registry| registry.get(&name))
                .cloned();

            let raw_mode = is_raw_body_directive(&name);
            let raw_body = if raw_mode && cursor < end {
                if name == "raw"
                    && custom_renderer.is_none()
                    && !state
                        .markdown_it()
                        .ext
                        .get::<RstOptions>()
                        .is_some_and(|o| o.raw_enabled)
                {
                    None
                } else {
                    let (text, _) = state.get_lines(cursor, end, body_indent, true);
                    Some(text)
                }
            } else {
                None
            };

            if custom_renderer.is_none() {
                match name.as_str() {
                    "class" => {
                        let classes = argument.trim().to_owned();
                        if !classes.is_empty() {
                            let marker = state.document.create_node(PendingClass { classes });
                            return Some((Some(marker), consumed));
                        }
                        return Some((None, consumed));
                    }
                    "default-role" => {
                        let role = argument.trim().to_ascii_lowercase();
                        let role = (!role.is_empty()).then_some(role);
                        let marker = state.document.create_node(DefaultRoleSwitch { role });
                        return Some((Some(marker), consumed));
                    }
                    "role" => {
                        if let Some((role_name, base)) = parse_role_definition(&argument) {
                            let class = options
                                .iter()
                                .find(|(k, _)| k == "class")
                                .map(|(_, v)| v.clone())
                                .unwrap_or_else(|| sanitize_class(&role_name));
                            let format = options
                                .iter()
                                .find(|(k, _)| k == "format")
                                .map(|(_, v)| v.clone());
                            state
                                .root_ext_mut()
                                .get_or_insert_default::<DynamicRoleMap>()
                                .define(&role_name, base, class, format);
                        }
                        return Some((None, consumed));
                    }
                    "parsed-literal" => {
                        let node = state.document.create_node(ParsedLiteral);
                        if cursor < end {
                            let (content, mapping) =
                                state.get_lines(cursor, end, body_indent, false);
                            let pending = state.pending_inline(content, mapping);
                            state.document.push_child(node, pending);
                        }
                        apply_directive_common_options(state, node, &options);
                        return Some((Some(node), consumed));
                    }
                    "csv-table" => {
                        let table = build_csv_table(
                            state,
                            &argument,
                            &options,
                            raw_body.as_deref().unwrap_or(""),
                        );
                        apply_directive_common_options(state, table, &options);
                        return Some((Some(table), consumed));
                    }
                    "line-block" => {
                        let lb = build_directive_line_block(state, cursor, end, body_indent);
                        apply_directive_common_options(state, lb, &options);
                        return Some((Some(lb), consumed));
                    }
                    _ => {}
                }
            }

            let node = state.document.create_node(Directive {
                data: DirectiveData {
                    name: name.clone(),
                    argument: argument.clone(),
                    options: options.clone(),
                    raw_body,
                },
                custom_renderer: custom_renderer.clone(),
            });

            if custom_renderer.is_none() && name == "rubric" {
                let pending = state.pending_inline(argument.trim().to_owned(), Default::default());
                state.document.push_child(node, pending);
            } else if custom_renderer.is_none()
                && matches!(name.as_str(), "epigraph" | "highlights" | "pull-quote")
                && cursor < end
            {
                tokenize_quote_body_with_attribution(state, node, cursor, end, min_indent, body_indent);
            } else if !raw_mode && cursor < end {
                let _ = state.tokenize_nested_range_with_indent(node, cursor..end, body_indent);
            }

            if name == "list-table"
                && custom_renderer.is_none()
                && let Some(table_node) =
                    build_list_table(state.document, node, &argument, &options)
            {
                apply_directive_common_options(state, table_node, &options);
                return Some((Some(table_node), consumed));
            }

            if name == "table"
                && custom_renderer.is_none()
                && let Some(table_node) =
                    unwrap_table_directive(state.document, node, &argument, &options)
            {
                apply_directive_common_options(state, table_node, &options);
                return Some((Some(table_node), consumed));
            }

            apply_directive_common_options(state, node, &options);
            return Some((Some(node), consumed));
        }

        // 2a. Anonymous hyperlink target: `.. __: url` or `__ url`
        if let Some(mut url) = parse_anonymous_target(&first_line) {
            if url.is_empty() {
                for line in start + 1..end {
                    let piece = state.get_line(line).trim();
                    if !piece.is_empty() {
                        url.push_str(piece);
                    }
                }
            }
            if !url.is_empty() {
                state
                    .root_ext_mut()
                    .get_or_insert_default::<TargetMap>()
                    .define_anonymous(url);
            }
            return Some((None, consumed));
        }

        // 2b. Explicit hyperlink target: `.. _name: url`
        if let Some((name, mut url)) = parse_hyperlink_target(&first_line) {
            if url.is_empty() {
                for line in start + 1..end {
                    let piece = state.get_line(line).trim();
                    if !piece.is_empty() {
                        url.push_str(piece);
                    }
                }
            }
            if !url.is_empty() {
                state
                    .root_ext_mut()
                    .get_or_insert_default::<TargetMap>()
                    .define_explicit(&name, url);
                return Some((None, consumed));
            }
            // Empty-URL target (`.. _name:`): may chain to the next target or mark the next block.
            state
                .root_ext_mut()
                .get_or_insert_default::<TargetMap>()
                .push_chained(&name, end);
            let anchor = state.document.create_node(TargetAnchor { name });
            return Some((Some(anchor), consumed));
        }

        // 3. Comment: consume silently.
        Some((None, consumed))
    }
}

fn apply_directive_common_options(
    state: &mut BlockState<'_>,
    node: NodeId,
    options: &[(String, String)],
) {
    for (k, v) in options {
        let trimmed = v.trim();
        if trimmed.is_empty() {
            continue;
        }
        if k == "class" {
            state
                .document
                .node_mut(node)
                .attrs_mut()
                .push(("class".into(), trimmed.to_owned()));
        } else if k == "name" {
            let id = slugify(trimmed);
            if !id.is_empty() {
                let has_id = state
                    .document
                    .node(node)
                    .attrs()
                    .iter()
                    .any(|(attr, _)| attr == "id");
                if !has_id {
                    state
                        .document
                        .node_mut(node)
                        .attrs_mut()
                        .push(("id".into(), id.clone()));
                }
                state
                    .root_ext_mut()
                    .get_or_insert_default::<TargetMap>()
                    .define_explicit(trimmed, format!("#{id}"));
            }
        }
    }
}

fn tokenize_quote_body_with_attribution(
    state: &mut BlockState<'_>,
    parent: NodeId,
    start: usize,
    end: usize,
    min_indent: usize,
    body_indent: usize,
) {
    let mut last_para_start = end;
    while last_para_start > start && !state.is_empty(last_para_start - 1) {
        last_para_start -= 1;
    }
    let attribution_split = if last_para_start > start
        && state.line_indent(last_para_start).max(0) as usize == min_indent
        && let Some(first_rest) =
            strip_attribution_prefix(state.get_line(last_para_start).trim_end())
    {
        let mut attr_text = first_rest.to_owned();
        for l in last_para_start + 1..end {
            attr_text.push('\n');
            attr_text.push_str(state.get_line(l).trim());
        }
        let mut body_end = last_para_start;
        while body_end > start && state.is_empty(body_end - 1) {
            body_end -= 1;
        }
        (body_end > start).then_some((body_end, attr_text))
    } else {
        None
    };

    if let Some((body_end, attr_text)) = attribution_split {
        let _ = state.tokenize_nested_range_with_indent(parent, start..body_end, body_indent);
        let attr_node = state.document.create_node(BlockquoteAttribution);
        let pending = state.pending_inline(attr_text, Default::default());
        state.document.push_child(attr_node, pending);
        state.document.push_child(parent, attr_node);
    } else {
        let _ = state.tokenize_nested_range_with_indent(parent, start..end, body_indent);
    }
}

fn build_directive_line_block(
    state: &mut BlockState<'_>,
    start: usize,
    end: usize,
    body_indent: usize,
) -> NodeId {
    let root_lb = state.document.create_node(LineBlock);
    let mut stack: Vec<(usize, NodeId)> = vec![(0, root_lb)];
    let mut line = start;
    while line < end {
        if state.is_empty(line) {
            let empty_line = state.document.create_node(LineBlockLine { is_empty: true });
            state
                .document
                .push_child(stack.last().unwrap().1, empty_line);
            line += 1;
            continue;
        }
        let text = state.get_line(line).trim().to_owned();
        let abs_indent = state.line_indent(line).max(0) as usize;
        let rel_indent = state
            .block_indent()
            .saturating_add(abs_indent)
            .saturating_sub(body_indent);
        while stack.len() > 1 && stack.last().unwrap().0 > rel_indent {
            stack.pop();
        }
        if rel_indent > stack.last().unwrap().0 {
            let nested = state.document.create_node(LineBlock);
            state.document.push_child(stack.last().unwrap().1, nested);
            stack.push((rel_indent, nested));
        }
        let line_node = state
            .document
            .create_node(LineBlockLine { is_empty: false });
        let pending = state.pending_inline(text, Default::default());
        state.document.push_child(line_node, pending);
        state
            .document
            .push_child(stack.last().unwrap().1, line_node);
        line += 1;
    }
    root_lb
}

fn unwrap_table_directive(
    document: &mut markdown_it::document::Document,
    directive_node: NodeId,
    caption: &str,
    options: &[(String, String)],
) -> Option<NodeId> {
    let children = document.children(directive_node);
    if children.len() != 1 || !document.node(children[0]).is::<Table>() {
        return None;
    }
    let table = document.take_children(directive_node).into_iter().next()?;
    let trimmed_caption = caption.trim();
    if !trimmed_caption.is_empty() {
        let cap = document.create_node(TableCaption {
            text: trimmed_caption.to_owned(),
        });
        if let Some(&first) = document.children(table).first() {
            document.insert_before(first, cap);
        } else {
            document.push_child(table, cap);
        }
    }
    if let Some((_, align)) = options.iter().find(|(k, _)| k == "align") {
        let align = align.trim();
        if !align.is_empty() {
            document
                .node_mut(table)
                .attrs_mut()
                .push(("class".into(), format!("align-{}", align.to_ascii_lowercase())));
        }
    }
    document.discard_node(directive_node);
    Some(table)
}

fn build_list_table(
    document: &mut markdown_it::document::Document,
    directive_node: NodeId,
    caption: &str,
    options: &[(String, String)],
) -> Option<NodeId> {
    let top_children = document.children(directive_node);
    if top_children.len() != 1 || !document.node(top_children[0]).is::<BulletList>() {
        return None;
    }
    let outer_list = top_children[0];
    let outer_items: Vec<NodeId> = document.children(outer_list).to_vec();
    if outer_items.is_empty() {
        return None;
    }

    let mut row_lists = Vec::with_capacity(outer_items.len());
    for &row_item in &outer_items {
        let children = document.children(row_item);
        if children.len() != 1 || !document.node(children[0]).is::<BulletList>() {
            return None;
        }
        row_lists.push(children[0]);
    }

    let header_rows = options
        .iter()
        .find(|(k, _)| k == "header-rows")
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0)
        .min(row_lists.len());

    let table = document.create_node(Table);
    if !caption.trim().is_empty() {
        let cap = document.create_node(TableCaption {
            text: caption.trim().to_owned(),
        });
        document.push_child(table, cap);
    }

    fn build_section(
        document: &mut markdown_it::document::Document,
        section_rows: &[NodeId],
        is_header: bool,
    ) -> Option<NodeId> {
        if section_rows.is_empty() {
            return None;
        }
        let section = if is_header {
            document.create_node(TableHead)
        } else {
            document.create_node(TableBody)
        };
        for &cell_list in section_rows {
            let tr = document.create_node(TableRow);
            let cell_items = document.take_children(cell_list);
            for cell_item in cell_items {
                debug_assert!(document.node(cell_item).is::<ListItem>());
                let cell = document.create_node(TableCell::new(is_header));
                for child in document.take_children(cell_item) {
                    document.push_child(cell, child);
                }
                document.discard_node(cell_item);
                document.push_child(tr, cell);
            }
            document.push_child(section, tr);
        }
        Some(section)
    }

    if let Some(thead) = build_section(document, &row_lists[..header_rows], true) {
        document.push_child(table, thead);
    }
    if let Some(tbody) = build_section(document, &row_lists[header_rows..], false) {
        document.push_child(table, tbody);
    }

    document.discard_node(directive_node);
    Some(table)
}

struct FootnoteDefHtmlRenderer;

impl NodeRenderer<FootnoteDef> for FootnoteDefHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        def: &FootnoteDef,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        let class = if def.is_citation {
            "citation"
        } else {
            "footnote"
        };
        context.cr(output);
        write_open_tag(
            output,
            "div",
            node.attrs(),
            &[("class", class), ("id", &def.id)],
        );
        context.cr(output);
        output.write_str("<span class=\"label\">[");
        write_escaped(output, &def.label);
        output.write_str("]</span>");
        context.cr(output);
        context.render_children(node.id(), output);
        write_close_tag(output, "div");
        context.cr(output);
    }
}

struct ParsedLiteralHtmlRenderer;

impl NodeRenderer<ParsedLiteral> for ParsedLiteralHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        _: &ParsedLiteral,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        context.cr(output);
        write_open_tag(output, "pre", node.attrs(), &[("class", "literal-block")]);
        context.render_children(node.id(), output);
        write_close_tag(output, "pre");
        context.cr(output);
    }
}

struct EmptyMarkerRenderer;

impl<T: markdown_it::document::NodeValue> NodeRenderer<T> for EmptyMarkerRenderer {
    fn render(&self, _: &Node, _: &T, _: &mut RenderContext<'_>, _: &mut Writer) {}
}

/// Parse a CSV line with configurable delimiter, quote char, and optional escape char.
fn parse_csv_row(line: &str, delim: char, quote: char, escape: Option<char>) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;

    while let Some(ch) = chars.next() {
        if escape == Some(ch)
            && let Some(next_ch) = chars.next()
        {
            current.push(next_ch);
            continue;
        }
        if in_quotes {
            if ch == quote {
                if chars.peek() == Some(&quote) {
                    chars.next();
                    current.push(quote);
                } else {
                    in_quotes = false;
                }
            } else {
                current.push(ch);
            }
        } else if ch == quote && current.trim().is_empty() {
            current.clear();
            in_quotes = true;
        } else if ch == delim {
            fields.push(current.trim().to_owned());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    fields.push(current.trim().to_owned());
    fields
}

fn build_csv_table(
    state: &mut BlockState<'_>,
    caption: &str,
    options: &[(String, String)],
    raw_body: &str,
) -> NodeId {
    let delim = options
        .iter()
        .find(|(k, _)| k == "delim")
        .and_then(|(_, v)| match v.trim() {
            "tab" => Some('\t'),
            "space" => Some(' '),
            other => other.chars().next(),
        })
        .unwrap_or(',');
    let quote = options
        .iter()
        .find(|(k, _)| k == "quote")
        .and_then(|(_, v)| v.trim().chars().next())
        .unwrap_or('"');
    let escape = options
        .iter()
        .find(|(k, _)| k == "escape")
        .and_then(|(_, v)| v.trim().chars().next());
    let header_rows_opt = options
        .iter()
        .find(|(k, _)| k == "header-rows")
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);

    let table = state.document.create_node(Table);
    if !caption.trim().is_empty() {
        let cap = state.document.create_node(TableCaption {
            text: caption.trim().to_owned(),
        });
        state.document.push_child(table, cap);
    }

    let mut head_rows: Vec<Vec<String>> = Vec::new();
    if let Some((_, header_line)) = options.iter().find(|(k, _)| k == "header") {
        head_rows.push(parse_csv_row(header_line, delim, quote, escape));
    }

    let mut body_rows: Vec<Vec<String>> = raw_body
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| parse_csv_row(line, delim, quote, escape))
        .collect();

    let take_head = header_rows_opt.min(body_rows.len());
    if take_head > 0 {
        let rest = body_rows.split_off(take_head);
        head_rows.extend(body_rows);
        body_rows = rest;
    }

    if !head_rows.is_empty() {
        let thead = state.document.create_node(TableHead);
        for row in head_rows {
            let tr = state.document.create_node(TableRow);
            for cell_src in row {
                let cell = state.document.create_node(TableCell::new(true));
                if !cell_src.is_empty() {
                    let _ = state.tokenize_nested_str(cell, &cell_src);
                }
                state.document.push_child(tr, cell);
            }
            state.document.push_child(thead, tr);
        }
        state.document.push_child(table, thead);
    }

    if !body_rows.is_empty() {
        let tbody = state.document.create_node(TableBody);
        for row in body_rows {
            let tr = state.document.create_node(TableRow);
            for cell_src in row {
                let cell = state.document.create_node(TableCell::new(false));
                if !cell_src.is_empty() {
                    let _ = state.tokenize_nested_str(cell, &cell_src);
                }
                state.document.push_child(tr, cell);
            }
            state.document.push_child(tbody, tr);
        }
        state.document.push_child(table, tbody);
    }

    table
}

pub fn add(md: &mut MarkdownIt) {
    md.block
        .add_rule::<ExplicitMarkupScanner>()
        .after::<TransitionScanner>();
    md.add_renderer::<Directive, _>("html", DirectiveHtmlRenderer);
    md.add_renderer::<Directive, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<FootnoteDef, _>("html", FootnoteDefHtmlRenderer);
    md.add_renderer::<FootnoteDef, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<ParsedLiteral, _>("html", ParsedLiteralHtmlRenderer);
    md.add_renderer::<ParsedLiteral, _>("text", PlainTextBlockRenderer);
    md.add_renderer::<TargetAnchor, _>("html", EmptyMarkerRenderer);
    md.add_renderer::<TargetAnchor, _>("text", EmptyMarkerRenderer);
    md.add_renderer::<PendingClass, _>("html", EmptyMarkerRenderer);
    md.add_renderer::<PendingClass, _>("text", EmptyMarkerRenderer);
    md.add_renderer::<DefaultRoleSwitch, _>("html", EmptyMarkerRenderer);
    md.add_renderer::<DefaultRoleSwitch, _>("text", EmptyMarkerRenderer);
}
