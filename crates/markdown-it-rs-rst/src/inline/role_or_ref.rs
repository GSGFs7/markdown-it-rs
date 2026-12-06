//! `.rst` interpreted-text roles (`` :role:`text` ``, `` `text`:role: ``, default `` `text` ``)
//! and backtick hyperlink references (`` `label <url>`_ ``, `` `ref`_ ``).

use std::fmt;

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId};
use markdown_it::parser::inline::{InlineRule, InlineState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::literal::InlineLiteralScanner;
use super::{is_valid_end_after, is_valid_start_before, unescape_rst};
use crate::options::{RoleRegistry, RoleRenderFn, RstOptions};
use crate::render_util::{write_close_tag, write_escaped, write_open_tag};

/// An interpreted-text role node (`` :role:`text` ``).
pub struct RstRole {
    pub role: String,
    pub text: String,
    /// Whether this node was produced from bare `` `text` `` using the default role.
    pub is_default: bool,
    /// Optional extra CSS class (e.g. from `.. role:: custom(base)`).
    pub extra_class: Option<String>,
    /// Optional target format list for derived `:raw:` roles (`:format: html`).
    pub raw_format: Option<String>,
    pub(crate) custom_renderer: Option<RoleRenderFn>,
}

impl fmt::Debug for RstRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RstRole")
            .field("role", &self.role)
            .field("text", &self.text)
            .field("is_default", &self.is_default)
            .field("extra_class", &self.extra_class)
            .field("raw_format", &self.raw_format)
            .field("has_custom_renderer", &self.custom_renderer.is_some())
            .finish()
    }
}

/// An inline internal hyperlink target (`` _`anchor text` ``).
#[derive(Debug, Clone)]
pub struct InlineTarget {
    pub id: String,
    pub text: String,
}

/// An unresolved footnote or citation reference (`[1]_`, `[#]_`, `[*]_`, `[CIT]_`).
#[derive(Debug, Clone)]
pub struct PendingFootnoteRef {
    pub raw_label: String,
}

/// A resolved footnote or citation reference link.
#[derive(Debug, Clone)]
pub struct FootnoteRef {
    pub href: String,
    pub label: String,
    pub is_citation: bool,
}

/// A resolved hyperlink (`<a href="...">`).
#[derive(Debug, Clone)]
pub struct RstLink {
    pub href: String,
    /// Leaf display text (used when the link has no child nodes).
    pub text: Option<String>,
}

/// An unresolved named or anonymous reference (`` `phrase`_ `` / `` `phrase`__ ``),
/// resolved by [`crate::core::references`].
#[derive(Debug, Clone)]
pub struct PendingReference {
    pub label: String,
    pub text: String,
    pub anonymous: bool,
}

/// An unresolved substitution reference (`|name|`), expanded by [`crate::core::substitutions`].
#[derive(Debug, Clone)]
pub struct SubstitutionRef {
    pub name: String,
}

fn parse_numeric_ref(text: &str) -> Option<(u32, Option<&str>)> {
    let trimmed = text.trim();
    let (num_part, frag) = match trimmed.split_once('#') {
        Some((n, f)) => (n.trim(), Some(f.trim()).filter(|f| !f.is_empty())),
        None => (trimmed, None),
    };
    if num_part.is_empty() || !num_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = num_part.parse::<u32>().ok()?;
    Some((num, frag))
}

struct RstRoleHtmlRenderer;

impl NodeRenderer<RstRole> for RstRoleHtmlRenderer {
    fn render(&self, node: &Node, role: &RstRole, _: &mut RenderContext<'_>, output: &mut Writer) {
        if let Some(custom) = &role.custom_renderer {
            custom(&role.role, &role.text, output);
            return;
        }

        let extra: Vec<(&str, &str)> = role
            .extra_class
            .as_deref()
            .filter(|c| !c.is_empty())
            .map(|c| vec![("class", c)])
            .unwrap_or_default();

        let name = role.role.as_str();
        match name {
            "emphasis" => {
                write_open_tag(output, "em", node.attrs(), &extra);
                write_escaped(output, &role.text);
                write_close_tag(output, "em");
            }
            "strong" => {
                write_open_tag(output, "strong", node.attrs(), &extra);
                write_escaped(output, &role.text);
                write_close_tag(output, "strong");
            }
            "literal" | "code" => {
                write_open_tag(output, "code", node.attrs(), &extra);
                write_escaped(output, &role.text);
                write_close_tag(output, "code");
            }
            "sub" | "subscript" => {
                write_open_tag(output, "sub", node.attrs(), &extra);
                write_escaped(output, &role.text);
                write_close_tag(output, "sub");
            }
            "sup" | "superscript" => {
                write_open_tag(output, "sup", node.attrs(), &extra);
                write_escaped(output, &role.text);
                write_close_tag(output, "sup");
            }
            "math" => {
                let class = match role.extra_class.as_deref() {
                    Some(c) if !c.is_empty() => format!("rst-math {c}"),
                    _ => "rst-math".to_owned(),
                };
                write_open_tag(output, "span", node.attrs(), &[("class", &class)]);
                write_escaped(output, &role.text);
                write_close_tag(output, "span");
            }
            "title-reference" | "title" | "t" => {
                write_open_tag(output, "cite", node.attrs(), &extra);
                write_escaped(output, &role.text);
                write_close_tag(output, "cite");
            }
            "abbreviation" | "ab" => {
                write_open_tag(output, "abbr", node.attrs(), &extra);
                write_escaped(output, &role.text);
                write_close_tag(output, "abbr");
            }
            "acronym" | "ac" => {
                write_open_tag(output, "abbr", node.attrs(), &extra);
                write_escaped(output, &role.text);
                write_close_tag(output, "abbr");
            }
            "pep" | "pep-reference" => {
                if let Some((num, frag)) = parse_numeric_ref(&role.text) {
                    let href = match frag {
                        Some(f) => format!("https://peps.python.org/pep-{num:04}#{f}"),
                        None => format!("https://peps.python.org/pep-{num:04}"),
                    };
                    let mut attrs: Vec<(&str, &str)> = vec![("href", &href)];
                    attrs.extend(extra);
                    write_open_tag(output, "a", node.attrs(), &attrs);
                    output.write_str(&format!("PEP {num}"));
                    write_close_tag(output, "a");
                } else {
                    write_escaped(output, &role.text);
                }
            }
            "rfc" | "rfc-reference" => {
                if let Some((num, frag)) = parse_numeric_ref(&role.text) {
                    let href = match frag {
                        Some(f) => format!("https://tools.ietf.org/html/rfc{num}.html#{f}"),
                        None => format!("https://tools.ietf.org/html/rfc{num}.html"),
                    };
                    let mut attrs: Vec<(&str, &str)> = vec![("href", &href)];
                    attrs.extend(extra);
                    write_open_tag(output, "a", node.attrs(), &attrs);
                    output.write_str(&format!("RFC {num}"));
                    write_close_tag(output, "a");
                } else {
                    write_escaped(output, &role.text);
                }
            }
            "raw" => {
                let is_html = role.raw_format.as_deref().is_some_and(|fmt| {
                    fmt.split_whitespace()
                        .any(|f| f.eq_ignore_ascii_case("html"))
                });
                if is_html {
                    output.write_str(&role.text);
                }
            }
            // Graceful fallback for unknown / Sphinx roles (e.g. `:py:func:`):
            _ => {
                let base_class = format!("rst-role rst-role-{}", sanitize_role_class(name));
                let class = match role.extra_class.as_deref() {
                    Some(c) if !c.is_empty() => format!("{base_class} {c}"),
                    _ => base_class,
                };
                write_open_tag(output, "code", node.attrs(), &[("class", &class)]);
                write_escaped(output, &role.text);
                write_close_tag(output, "code");
            }
        }
    }
}

struct RstRoleTextRenderer;

impl NodeRenderer<RstRole> for RstRoleTextRenderer {
    fn render(&self, _: &Node, role: &RstRole, _: &mut RenderContext<'_>, output: &mut Writer) {
        match role.role.as_str() {
            "pep" | "pep-reference" => {
                if let Some((num, _)) = parse_numeric_ref(&role.text) {
                    output.write_str(&format!("PEP {num}"));
                } else {
                    output.write_str(&role.text);
                }
            }
            "rfc" | "rfc-reference" => {
                if let Some((num, _)) = parse_numeric_ref(&role.text) {
                    output.write_str(&format!("RFC {num}"));
                } else {
                    output.write_str(&role.text);
                }
            }
            "raw" => {}
            _ => output.write_str(&role.text),
        }
    }
}

struct RstLinkHtmlRenderer;

impl NodeRenderer<RstLink> for RstLinkHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        link: &RstLink,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        write_open_tag(output, "a", node.attrs(), &[("href", &link.href)]);
        if node.children().is_empty() {
            if let Some(text) = &link.text {
                write_escaped(output, text);
            }
        } else {
            context.render_children(node.id(), output);
        }
        write_close_tag(output, "a");
    }
}

struct RstLinkTextRenderer;

impl NodeRenderer<RstLink> for RstLinkTextRenderer {
    fn render(
        &self,
        node: &Node,
        link: &RstLink,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        if node.children().is_empty() {
            if let Some(text) = &link.text {
                output.write_str(text);
            }
        } else {
            context.render_children(node.id(), output);
        }
    }
}

struct PendingReferenceFallbackRenderer;

impl NodeRenderer<PendingReference> for PendingReferenceFallbackRenderer {
    fn render(
        &self,
        _: &Node,
        pref: &PendingReference,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        if context.format() == "html" {
            write_escaped(output, &pref.text);
        } else {
            output.write_str(&pref.text);
        }
    }
}

struct SubstitutionRefFallbackRenderer;

impl NodeRenderer<SubstitutionRef> for SubstitutionRefFallbackRenderer {
    fn render(
        &self,
        _: &Node,
        sub: &SubstitutionRef,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        let literal = format!("|{}|", sub.name);
        if context.format() == "html" {
            write_escaped(output, &literal);
        } else {
            output.write_str(&literal);
        }
    }
}

struct InlineTargetHtmlRenderer;

impl NodeRenderer<InlineTarget> for InlineTargetHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        target: &InlineTarget,
        _: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        write_open_tag(
            output,
            "span",
            node.attrs(),
            &[("class", "target"), ("id", &target.id)],
        );
        write_escaped(output, &target.text);
        write_close_tag(output, "span");
    }
}

struct InlineTargetTextRenderer;

impl NodeRenderer<InlineTarget> for InlineTargetTextRenderer {
    fn render(
        &self,
        _: &Node,
        target: &InlineTarget,
        _: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        output.write_str(&target.text);
    }
}

struct PendingFootnoteRefFallbackRenderer;

impl NodeRenderer<PendingFootnoteRef> for PendingFootnoteRefFallbackRenderer {
    fn render(
        &self,
        _: &Node,
        pref: &PendingFootnoteRef,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        let literal = format!("[{}]_", pref.raw_label);
        if context.format() == "html" {
            write_escaped(output, &literal);
        } else {
            output.write_str(&literal);
        }
    }
}

struct FootnoteRefHtmlRenderer;

impl NodeRenderer<FootnoteRef> for FootnoteRefHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        fref: &FootnoteRef,
        _: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        let class = if fref.is_citation {
            "citation-reference"
        } else {
            "footnote-reference"
        };
        write_open_tag(
            output,
            "a",
            node.attrs(),
            &[("class", class), ("href", &fref.href)],
        );
        if fref.is_citation {
            output.write_char('[');
            write_escaped(output, &fref.label);
            output.write_char(']');
        } else {
            output.write_str("<sup>[");
            write_escaped(output, &fref.label);
            output.write_str("]</sup>");
        }
        write_close_tag(output, "a");
    }
}

struct FootnoteRefTextRenderer;

impl NodeRenderer<FootnoteRef> for FootnoteRefTextRenderer {
    fn render(&self, _: &Node, fref: &FootnoteRef, _: &mut RenderContext<'_>, output: &mut Writer) {
        output.write_char('[');
        output.write_str(&fref.label);
        output.write_char(']');
    }
}

fn sanitize_role_class(name: &str) -> String {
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

/// Whether `before` ends with a `:name:` sequence that failed prefix-role start
/// boundaries (for example `foo:sub:` or `::sub:`), so a trailing `` `text` ``
/// is not misparsed as a standalone default-role span.
fn ends_with_rejected_role_marker(before: &str) -> bool {
    let Some(without_trailing) = before.strip_suffix(':') else {
        return false;
    };
    let Some(open_colon) = without_trailing.rfind(':') else {
        return false;
    };
    is_valid_role_name(&without_trailing[open_colon + 1..])
}
fn is_valid_role_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(':')
        && !name.ends_with(':')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | ':'))
}

/// Scan `` `...` `` starting at index 0, returning `(body, consumed_bytes_through_closing_backtick)`.
fn scan_single_backtick_span(rem: &str) -> Option<(&str, usize)> {
    let rest = rem.strip_prefix('`')?;
    if rest.starts_with('`') {
        return None;
    }
    let first = rest.chars().next()?;
    if first.is_whitespace() {
        return None;
    }

    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next_len = rest[i + 1..].chars().next().map_or(1, char::len_utf8);
            i += 1 + next_len;
            continue;
        }
        if bytes[i] == b'`' {
            let body = &rest[..i];
            if !body.is_empty() && !body.chars().next_back().is_some_and(char::is_whitespace) {
                return Some((body, 1 + i + 1));
            }
            return None;
        }
        let step = rest[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
    }
    None
}

/// Scan `:role:` at the start of `s`, returning `(role_name, bytes_consumed)`.
fn scan_role_marker(s: &str) -> Option<(&str, usize)> {
    let rest = s.strip_prefix(':')?;
    // Allow Sphinx domain colons inside role names (`:py:func:`), stopping before `` ` `` or boundary.
    let bytes = rest.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b':' {
            let after = &rest[idx + 1..];
            // A role marker ends at `:` when followed by `` ` `` (prefix) or end-boundary (postfix).
            if after.starts_with('`') || is_valid_end_after(after.chars().next()) {
                let candidate = &rest[..idx];
                if is_valid_role_name(candidate) {
                    return Some((candidate, 1 + idx + 1));
                }
            }
        } else if !(b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) {
            return None;
        }
    }
    None
}

/// Parse `` label <url> `` embedded URI inside a backtick link reference.
enum EmbeddedTarget {
    Uri { display: String, url: String },
    Alias { display: String, target: String },
}

fn split_embedded_uri(body: &str) -> Option<EmbeddedTarget> {
    let trimmed = body.trim();
    if !trimmed.ends_with('>') {
        return None;
    }
    let open = trimmed.rfind('<')?;
    // Escaped `\<` does not start an embedded URI/alias.
    if open > 0 && trimmed.as_bytes()[open - 1] == b'\\' {
        return None;
    }
    let raw_inner = trimmed[open + 1..trimmed.len() - 1].trim();
    if raw_inner.is_empty() {
        return None;
    }
    let label = trimmed[..open].trim();

    if let Some(target_part) = raw_inner.strip_suffix('_')
        && !target_part.ends_with('\\')
        && !target_part.is_empty()
    {
        let target = unescape_rst(target_part.trim());
        let display = if label.is_empty() {
            target.clone()
        } else {
            unescape_rst(label)
        };
        return Some(EmbeddedTarget::Alias { display, target });
    }

    let url = unescape_rst(raw_inner);
    let display = if label.is_empty() {
        url.clone()
    } else {
        unescape_rst(label)
    };
    Some(EmbeddedTarget::Uri { display, url })
}

/// Inline rule for prefix roles: `` :role:`text` ``.
pub struct PrefixRoleScanner;

fn scan_prefix_role(rem: &str) -> Option<(&str, &str, usize)> {
    let (role, role_len) = scan_role_marker(rem)?;
    let (body, span_len) = scan_single_backtick_span(&rem[role_len..])?;
    let total = role_len + span_len;
    if !is_valid_end_after(rem[total..].chars().next()) {
        return None;
    }
    Some((role, body, total))
}

impl InlineRule for PrefixRoleScanner {
    const MARKER: char = ':';
    const NAMES: &'static [&'static str] = &["rst_prefix_role"];

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        let prev = state.prev_char();
        if !is_valid_start_before(prev) || prev == Some(':') {
            return None;
        }
        scan_prefix_role(state.remaining()).map(|(_, _, len)| len)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let prev = state.prev_char();
        if !is_valid_start_before(prev) || prev == Some(':') {
            return None;
        }
        let (role, body, len) = scan_prefix_role(state.remaining())?;
        let role_name = role.to_ascii_lowercase();
        let text = unescape_rst(body);
        let custom_renderer = state
            .markdown_it()
            .ext
            .get::<RoleRegistry>()
            .and_then(|registry| registry.get(&role_name))
            .cloned();
        let node = state.document.create_node(RstRole {
            role: role_name,
            text,
            is_default: false,
            extra_class: None,
            raw_format: None,
            custom_renderer,
        });
        Some((Some(node), len))
    }
}

/// Inline rule for `` `text`:role: ``, `` `label <url>`_ ``, `` `ref`_ ``, and default `` `text` ``.
pub struct BacktickScanner;

enum BacktickMatch<'a> {
    Role {
        role: &'a str,
        body: &'a str,
        len: usize,
    },
    Reference {
        body: &'a str,
        anonymous: bool,
        len: usize,
    },
    DefaultRole {
        body: &'a str,
        len: usize,
    },
}

fn scan_backtick(rem: &str) -> Option<BacktickMatch<'_>> {
    let (body, span_len) = scan_single_backtick_span(rem)?;
    let after = &rem[span_len..];

    // 1. Postfix role: `` `text`:role: ``
    if let Some((role, role_len)) = scan_role_marker(after) {
        let total = span_len + role_len;
        if is_valid_end_after(rem[total..].chars().next()) {
            return Some(BacktickMatch::Role {
                role,
                body,
                len: total,
            });
        }
    }

    // 2. Phrase reference or embedded URI: `` `...`_ `` (or anonymous `` `...`__ ``)
    if let Some(rest_after_under) = after.strip_prefix("__") {
        let total = span_len + 2;
        if is_valid_end_after(rest_after_under.chars().next()) {
            return Some(BacktickMatch::Reference {
                body,
                anonymous: true,
                len: total,
            });
        }
    } else if let Some(rest_after_under) = after.strip_prefix('_') {
        let total = span_len + 1;
        if is_valid_end_after(rest_after_under.chars().next()) {
            return Some(BacktickMatch::Reference {
                body,
                anonymous: false,
                len: total,
            });
        }
    }

    // 3. Default interpreted text role: `` `text` ``
    if is_valid_end_after(after.chars().next()) {
        return Some(BacktickMatch::DefaultRole {
            body,
            len: span_len,
        });
    }

    None
}

impl InlineRule for BacktickScanner {
    const MARKER: char = '`';
    const NAMES: &'static [&'static str] = &["rst_backtick"];

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        if !is_valid_start_before(state.prev_char())
            || ends_with_rejected_role_marker(state.before())
        {
            return None;
        }
        scan_backtick(state.remaining()).map(|m| match m {
            BacktickMatch::Role { len, .. }
            | BacktickMatch::Reference { len, .. }
            | BacktickMatch::DefaultRole { len, .. } => len,
        })
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if !is_valid_start_before(state.prev_char())
            || ends_with_rejected_role_marker(state.before())
        {
            return None;
        }
        let matched = scan_backtick(state.remaining())?;
        match matched {
            BacktickMatch::Role { role, body, len } => {
                let role_name = role.to_ascii_lowercase();
                let text = unescape_rst(body);
                let custom_renderer = state
                    .markdown_it()
                    .ext
                    .get::<RoleRegistry>()
                    .and_then(|registry| registry.get(&role_name))
                    .cloned();
                let node = state.document.create_node(RstRole {
                    role: role_name,
                    text,
                    is_default: false,
                    extra_class: None,
                    raw_format: None,
                    custom_renderer,
                });
                Some((Some(node), len))
            }
            BacktickMatch::Reference {
                body,
                anonymous,
                len,
            } => {
                let node = match split_embedded_uri(body) {
                    Some(EmbeddedTarget::Uri { display, url }) => {
                        let href = state.markdown_it().link_formatter.normalize_link(&url);
                        state.document.create_node(RstLink {
                            href,
                            text: Some(display),
                        })
                    }
                    Some(EmbeddedTarget::Alias { display, target }) => {
                        state.document.create_node(PendingReference {
                            label: target,
                            text: display,
                            anonymous: false,
                        })
                    }
                    None => {
                        let text = unescape_rst(body);
                        state.document.create_node(PendingReference {
                            label: text.clone(),
                            text,
                            anonymous,
                        })
                    }
                };
                Some((Some(node), len))
            }
            BacktickMatch::DefaultRole { body, len } => {
                let role_name = state
                    .markdown_it()
                    .ext
                    .get::<RstOptions>()
                    .map_or_else(|| "title-reference".to_owned(), |o| o.default_role.clone());
                let text = unescape_rst(body);
                let custom_renderer = state
                    .markdown_it()
                    .ext
                    .get::<RoleRegistry>()
                    .and_then(|registry| registry.get(&role_name))
                    .cloned();
                let node = state.document.create_node(RstRole {
                    role: role_name,
                    text,
                    is_default: true,
                    extra_class: None,
                    raw_format: None,
                    custom_renderer,
                });
                Some((Some(node), len))
            }
        }
    }
}

/// Inline rule for substitution references (`|name|`).
pub struct SubstitutionScanner;

fn scan_substitution_ref(rem: &str) -> Option<(&str, usize)> {
    let rest = rem.strip_prefix('|')?;
    let first = rest.chars().next()?;
    if first.is_whitespace() || first == '|' {
        return None;
    }
    let close = rest.find('|')?;
    let body = &rest[..close];
    if body.is_empty()
        || body.contains('\n')
        || body.chars().next_back().is_some_and(char::is_whitespace)
    {
        return None;
    }
    let total = 1 + close + 1;
    if !is_valid_end_after(rem[total..].chars().next()) {
        return None;
    }
    Some((body, total))
}

impl InlineRule for SubstitutionScanner {
    const MARKER: char = '|';
    const NAMES: &'static [&'static str] = &["rst_substitution"];

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        scan_substitution_ref(state.remaining()).map(|(_, len)| len)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        let (body, len) = scan_substitution_ref(state.remaining())?;
        let name = unescape_rst(body);
        let node = state.document.create_node(SubstitutionRef { name });
        Some((Some(node), len))
    }
}

/// Inline rule for inline internal targets (`` _`anchor text` ``).
pub struct InlineTargetScanner;

fn scan_inline_target(rem: &str) -> Option<(&str, usize)> {
    let rest = rem.strip_prefix('_')?;
    let (body, span_len) = scan_single_backtick_span(rest)?;
    let total = 1 + span_len;
    if !is_valid_end_after(rem[total..].chars().next()) {
        return None;
    }
    Some((body, total))
}

impl InlineRule for InlineTargetScanner {
    const MARKER: char = '_';
    const NAMES: &'static [&'static str] = &["rst_inline_target"];

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        scan_inline_target(state.remaining()).map(|(_, len)| len)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        let (body, len) = scan_inline_target(state.remaining())?;
        let text = unescape_rst(body);
        let id = crate::options::slugify(&text);
        let node = state.document.create_node(InlineTarget { id, text });
        Some((Some(node), len))
    }
}

/// Inline rule for footnote & citation references (`[1]_`, `[#]_`, `[#note]_`, `[*]_`, `[CIT]_`).
pub struct FootnoteRefScanner;

fn is_valid_footnote_label(label: &str) -> bool {
    if label.is_empty() || label.contains(char::is_whitespace) {
        return false;
    }
    if label == "#" || label == "*" {
        return true;
    }
    if let Some(rest) = label.strip_prefix('#') {
        return !rest.is_empty()
            && rest
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.' | '+'));
    }
    label
        .chars()
        .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.' | '+'))
}

fn scan_footnote_ref(rem: &str) -> Option<(&str, usize)> {
    let rest = rem.strip_prefix('[')?;
    let close = rest.find("]_")?;
    let label = &rest[..close];
    if !is_valid_footnote_label(label) {
        return None;
    }
    let total = 1 + close + 2;
    if !is_valid_end_after(rem[total..].chars().next()) {
        return None;
    }
    Some((label, total))
}

impl InlineRule for FootnoteRefScanner {
    const MARKER: char = '[';
    const NAMES: &'static [&'static str] = &["rst_footnote_ref"];

    fn check(state: &mut InlineState<'_>) -> Option<usize> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        scan_footnote_ref(state.remaining()).map(|(_, len)| len)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        if !is_valid_start_before(state.prev_char()) {
            return None;
        }
        let (label, len) = scan_footnote_ref(state.remaining())?;
        let node = state.document.create_node(PendingFootnoteRef {
            raw_label: label.to_owned(),
        });
        Some((Some(node), len))
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.inline.add_rule::<PrefixRoleScanner>();
    md.inline.add_rule::<SubstitutionScanner>();
    md.inline.add_rule::<InlineTargetScanner>();
    md.inline.add_rule::<FootnoteRefScanner>();
    md.inline
        .add_rule::<BacktickScanner>()
        .after::<InlineLiteralScanner>();
    md.add_renderer::<RstRole, _>("html", RstRoleHtmlRenderer);
    md.add_renderer::<RstRole, _>("text", RstRoleTextRenderer);
    md.add_renderer::<RstLink, _>("html", RstLinkHtmlRenderer);
    md.add_renderer::<RstLink, _>("text", RstLinkTextRenderer);
    md.add_renderer::<PendingReference, _>("html", PendingReferenceFallbackRenderer);
    md.add_renderer::<PendingReference, _>("text", PendingReferenceFallbackRenderer);
    md.add_renderer::<SubstitutionRef, _>("html", SubstitutionRefFallbackRenderer);
    md.add_renderer::<SubstitutionRef, _>("text", SubstitutionRefFallbackRenderer);
    md.add_renderer::<InlineTarget, _>("html", InlineTargetHtmlRenderer);
    md.add_renderer::<InlineTarget, _>("text", InlineTargetTextRenderer);
    md.add_renderer::<PendingFootnoteRef, _>("html", PendingFootnoteRefFallbackRenderer);
    md.add_renderer::<PendingFootnoteRef, _>("text", PendingFootnoteRefFallbackRenderer);
    md.add_renderer::<FootnoteRef, _>("html", FootnoteRefHtmlRenderer);
    md.add_renderer::<FootnoteRef, _>("text", FootnoteRefTextRenderer);
}
