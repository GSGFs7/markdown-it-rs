//! Directive syntax: text (`:name{k=v}`), leaf (`::name{k=v}`), and container
//! (`:::name{k=v}\n...\n:::`).
//!
//! By default, text directives render as `<span class="directive name">` and block
//! directives as `<div class="directive name">` with parsed attributes appended.
//! Use [`add_render`] to register custom renderers by kind and name.
//!
//! # Security
//!
//! Directive attributes are HTML-escaped, not sanitized (event handlers, CSS,
//! URLs, etc. are not validated). Enable only for trusted input or sanitize the
//! rendered HTML. In custom renderers, use [`DirectiveRenderer::text`] for
//! untrusted text, validate URL attributes, and reserve
//! [`DirectiveRenderer::text_raw`] for trusted HTML.
//!
//! ```rust
//! use markdown_it::MarkdownIt;
//! use markdown_it::plugins::directives::{self, DirectiveKind, DirectiveNode, DirectiveRenderer};
//!
//! fn render_badge(
//!     _: DirectiveKind,
//!     _: &str,
//!     attrs: &[(String, String)],
//!     _: DirectiveNode<'_>,
//!     fmt: &mut DirectiveRenderer<'_, '_>,
//! ) {
//!     let label = attrs.iter().find(|(k, _)| k == "label").map_or("", |(_, v)| v.as_str());
//!     fmt.open("mark", &[("class".into(), "badge".to_owned())]);
//!     fmt.text(label);
//!     fmt.close("mark");
//! }
//!
//! let mut md = MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(&mut md);
//! directives::add(&mut md);
//! directives::add_render(&mut md, DirectiveKind::Text, "badge", render_badge);
//! assert_eq!(
//!     md.render("status: :badge{label=\"Beta\"}").trim(),
//!     r#"<p>status: <mark class="badge">Beta</mark></p>"#,
//! );
//! ```

use std::collections::HashMap;
use std::fmt::Debug;

use crate::MarkdownIt;
use crate::common::extset::{NodeExtSet, RenderExtSet};
use crate::document::{Document, HtmlAttribute, Node, NodeId, NodeValue};
use crate::parser::block::{BlockRule, BlockState};
use crate::parser::inline::{InlineRule, InlineState};
use crate::render::{
    NodeRenderer,
    RenderContext,
    RenderOptions,
    TransparentRenderer,
    Writer,
    write_html_close,
    write_html_open,
    write_html_open_with,
    write_html_self_close,
};

// --- render ---

/// Parsed directive attributes.
pub type Attrs = Vec<(String, String)>;

#[derive(Debug, Clone)]
/// Inline directive parsed from `:name{key=value}`.
pub struct TextDirective {
    /// Directive name after the marker.
    pub name: String,
    /// Parsed directive attributes.
    pub attrs: Attrs,
}

#[derive(Debug, Clone)]
/// Block directive parsed from `::name{key=value}`.
pub struct LeafDirective {
    /// Directive name after the marker.
    pub name: String,
    /// Parsed directive attributes.
    pub attrs: Attrs,
}

#[derive(Debug, Clone)]
/// Block directive parsed from a fenced `:::name` container.
pub struct ContainerDirective {
    /// Directive name after the opening marker.
    pub name: String,
    /// Parsed directive attributes.
    pub attrs: Attrs,
}

// --- scanner ---

impl InlineRule for TextDirective {
    const MARKER: char = ':';
    const NAMES: &'static [&'static str] = &["text_directive"];

    fn check(context: &mut InlineState<'_>) -> Option<usize> {
        let preceded_by_colon = context.prev_char() == Some(':');
        scan_text_directive(context.remaining(), preceded_by_colon).map(|(_, _, len)| len)
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        let preceded_by_colon = state.prev_char() == Some(':');
        let (name, attrs, len) = scan_text_directive(state.remaining(), preceded_by_colon)?;

        let md = state.markdown_it();
        let node = state.document.create_node(TextDirective {
            name: name.clone(),
            attrs,
        });
        attach_render(
            state.document.node_mut(node).ext_mut(),
            md,
            DirectiveKind::Text,
            &name,
        );

        Some((Some(node), len))
    }
}

/// Block rule for leaf directives (`::name{key=value}`).
pub struct LeafDirectiveScanner;

impl BlockRule for LeafDirectiveScanner {
    const MARKERS: &'static [char] = &[':'];
    const NAMES: &'static [&'static str] = &["leaf_directive"];

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        // it should be a codeblocks
        if state.line_indent(state.line) >= state.md.max_indent {
            return None;
        }

        let (name, attrs) = scan_leaf_directive(state.get_line(state.line))?;

        let node = state.document.create_node(LeafDirective {
            name: name.clone(),
            attrs,
        });
        attach_render(
            state.document.node_mut(node).ext_mut(),
            state.md,
            DirectiveKind::Leaf,
            &name,
        );

        Some((Some(node), 1))
    }
}

/// Block rule for container directives (`:::name{key=value} ... :::`).
pub struct ContainerDirectiveScanner;

impl ContainerDirectiveScanner {
    fn scan_line(line: &str) -> Option<(usize, String, Attrs)> {
        let line = line.trim_end();
        // lenght of ':'
        let marker_len = line.bytes().take_while(|b| *b == b':').count();
        // must greater than or equal to 3
        if marker_len < 3 {
            return None;
        }

        // skip marker
        let mut pos = marker_len;
        pos += line[pos..].len() - line[pos..].trim_start().len();
        // skip name
        let (name, name_len) = parse_name(&line[pos..])?;
        pos += name_len;
        pos += line[pos..].len() - line[pos..].trim_start().len();
        // skip attributes
        let (attrs, attrs_len) = parse_attrs(&line[pos..])?;
        pos += attrs_len;
        // no other chars
        if !line[pos..].trim().is_empty() {
            return None;
        }

        Some((marker_len, name, attrs))
    }

    fn scan(state: &mut BlockState<'_>) -> Option<(usize, String, Attrs)> {
        // it should be code blocks
        if state.line_indent(state.line) >= state.md.max_indent {
            return None;
        }

        Self::scan_line(state.get_line(state.line))
    }

    // Find the matching fence while respecting nested directives and outdents.
    fn scan_end<'a>(
        start_line: usize,
        line_max: usize,
        marker_len: usize,
        max_indent: i32,
        get_line: impl Fn(usize) -> (&'a str, i32, bool),
    ) -> (usize, bool) {
        let mut marker_stack = vec![marker_len];
        for next_line in start_line + 1..line_max {
            let (line, indent, empty) = get_line(next_line);
            if !empty && indent < 0 {
                return (next_line, false);
            }
            if indent >= max_indent {
                continue;
            }
            if Self::is_close(line, *marker_stack.last().unwrap()) {
                marker_stack.pop();
                if marker_stack.is_empty() {
                    return (next_line, true);
                }
            } else if let Some((nested_marker_len, _, _)) = Self::scan_line(line) {
                marker_stack.push(nested_marker_len);
            }
        }
        (line_max, false)
    }

    fn is_close(line: &str, marker_len: usize) -> bool {
        let line = line.trim_end();
        let len = line.bytes().take_while(|b| *b == b':').count();
        // marker lenght avail & no other chars
        len >= marker_len && line[len..].trim().is_empty()
    }
}

impl BlockRule for ContainerDirectiveScanner {
    const MARKERS: &'static [char] = &[':'];
    const NAMES: &'static [&'static str] = &["container_directive"];

    fn check(state: &mut BlockState<'_>) -> Option<()> {
        Self::scan(state).map(|_| ())
    }

    fn run(state: &mut BlockState<'_>) -> Option<(Option<NodeId>, usize)> {
        let (marker_len, name, attrs) = Self::scan(state)?;

        let start_line = state.line;
        let (next_line, have_end_marker) = Self::scan_end(
            start_line,
            state.line_max,
            marker_len,
            state.md.max_indent,
            |line| {
                (
                    state.get_line(line),
                    state.line_indent(line),
                    state.is_empty(line),
                )
            },
        );

        // new node
        let directive_node = state.document.create_node(ContainerDirective {
            name: name.clone(),
            attrs,
        });
        attach_render(
            state.document.node_mut(directive_node).ext_mut(),
            state.md,
            DirectiveKind::Container,
            &name,
        );

        let _ = state.tokenize_nested_range(directive_node, start_line + 1..next_line);
        Some((
            Some(directive_node),
            next_line - start_line + if have_end_marker { 1 } else { 0 },
        ))
    }
}

// --- custom ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// Directive variant used when registering and invoking custom renderers.
pub enum DirectiveKind {
    /// Inline text directive, e.g. `:name{key=value}`.
    Text,
    /// Leaf block directive, e.g. `::name{key=value}`.
    Leaf,
    /// Container block directive, e.g. `:::name{key=value} ... :::`.
    Container,
}

/// Custom renderer callback for a directive. Render children with `fmt.contents(node.children())`.
///
/// See the [module security note](self#security) regarding escaping and sanitization.
pub type DirectiveRenderFn =
    fn(DirectiveKind, &str, &[(String, String)], DirectiveNode<'_>, &mut DirectiveRenderer<'_, '_>);

/// Read-only view of a directive node and its owning document.
#[derive(Clone, Copy, Debug)]
pub struct DirectiveNode<'a> {
    document: &'a Document,
    node: &'a Node,
}

impl<'a> DirectiveNode<'a> {
    /// Return the node's payload type name.
    pub fn name(self) -> &'static str {
        self.node.name()
    }

    /// Return `true` if this node's payload has concrete type `T`.
    pub fn is<T: NodeValue>(self) -> bool {
        self.node.is::<T>()
    }

    /// Downcast and borrow this node's payload as `T`.
    pub fn cast<T: NodeValue>(self) -> Option<&'a T> {
        self.node.cast::<T>()
    }

    /// Borrow this node's HTML attributes.
    pub fn attrs(self) -> &'a [HtmlAttribute] {
        self.node.attrs()
    }

    /// Best-effort source offsets for this node (see [`Node::srcmap`]).
    #[cfg(feature = "sourcemap")]
    pub fn srcmap(self) -> Option<crate::common::sourcemap::SourcePos> {
        self.node.srcmap()
    }

    /// Borrow this node's extension set.
    pub fn ext(self) -> &'a NodeExtSet {
        self.node.ext()
    }

    /// Iterate over this node's direct children.
    pub fn children(self) -> impl ExactSizeIterator<Item = Self> + 'a {
        self.node.children().iter().map(move |&id| Self {
            document: self.document,
            node: self.document.node(id),
        })
    }
}

/// HTML rendering services for directive callbacks.
pub struct DirectiveRenderer<'r, 'd> {
    context: &'r mut RenderContext<'d>,
    output: &'r mut Writer,
}

impl DirectiveRenderer<'_, '_> {
    /// Borrow the active [`RenderOptions`].
    pub fn options(&self) -> &RenderOptions {
        self.context.options()
    }

    /// Return whether XHTML-style self-closing tags are enabled.
    pub fn is_xhtml(&self) -> bool {
        self.options().xhtml_out
    }

    /// Write an opening HTML tag `<tag ...>` with escaped attribute values.
    pub fn open(&mut self, tag: &str, attrs: &[HtmlAttribute]) {
        write_html_open(self.output, tag, attrs);
    }

    /// Write a closing HTML tag `</tag>`.
    pub fn close(&mut self, tag: &str) {
        write_html_close(self.output, tag);
    }

    /// Write a self-closing HTML tag (`<tag ...>` or `<tag ... />` when XHTML mode is enabled).
    pub fn self_close(&mut self, tag: &str, attrs: &[HtmlAttribute]) {
        write_html_self_close(self.output, tag, attrs, self.context.options().xhtml_out);
    }

    /// Render the given child nodes into the output stream.
    ///
    /// # Panics
    ///
    /// Panics if any node belongs to a different document than the one being rendered.
    pub fn contents<'a>(&mut self, nodes: impl IntoIterator<Item = DirectiveNode<'a>>) {
        for node in nodes {
            assert!(
                std::ptr::eq(self.context.document(), node.document),
                "directive node belongs to another document"
            );
            // `render_node` already guards recursive stack growth on its cold path.
            self.context.render_node(node.node.id(), self.output);
        }
    }

    /// Ensure the output ends with a newline unless it is empty.
    pub fn cr(&mut self) {
        self.context.cr(self.output);
    }

    /// Write a soft line break (`<br>` + newline when `options().breaks` is enabled, otherwise a newline).
    pub fn softbreak(&mut self) {
        if self.options().breaks {
            self.self_close("br", &[]);
        }
        self.cr();
    }

    /// Write HTML-escaped text (safe for untrusted user text).
    pub fn text(&mut self, text: &str) {
        self.output.write_escaped_html(text);
    }

    /// Write raw HTML verbatim without escaping (trusted HTML only).
    pub fn text_raw(&mut self, text: &str) {
        self.output.write_str(text);
    }

    /// Mutably borrow the per-render [`RenderExtSet`].
    pub fn ext(&mut self) -> &mut RenderExtSet {
        self.context.ext()
    }
}

#[derive(Default)]
struct DirectiveRenderers {
    map: HashMap<(DirectiveKind, String), DirectiveRenderFn>,
}

impl Debug for DirectiveRenderers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectiveRenderers")
            .field("len", &self.map.len())
            .finish()
    }
}

#[derive(Clone, Copy)]
struct DirectiveRendererExt(DirectiveRenderFn);

impl Debug for DirectiveRendererExt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectiveRendererExt").finish()
    }
}

// --- helper method ---

fn attach_render(ext: &mut NodeExtSet, md: &MarkdownIt, kind: DirectiveKind, name: &str) {
    if let Some(renderers) = md.ext.get::<DirectiveRenderers>()
        && let Some(render) = renderers.map.get(&(kind, name.to_owned()))
    {
        ext.insert(DirectiveRendererExt(*render));
    }
}

// scan a text directive from the current inline position
fn scan_text_directive(src: &str, preceded_by_colon: bool) -> Option<(String, Attrs, usize)> {
    // avoid affect other directive
    if !src.starts_with(':') || src.starts_with("::") {
        return None;
    }
    if preceded_by_colon {
        return None;
    }

    let mut pos = 1;
    let (name, name_len) = parse_name(&src[pos..])?;
    pos += name_len;
    pos += src[pos..].len() - src[pos..].trim_start().len();
    let (attrs, attrs_len) = parse_attrs(&src[pos..])?;
    pos += attrs_len;

    Some((name, attrs, pos))
}

// scan a leaf directive from one block line
fn scan_leaf_directive(line: &str) -> Option<(String, Attrs)> {
    let line = line.trim_end();
    if !line.starts_with("::") || line.starts_with(":::") {
        return None;
    }

    let mut pos = 2;
    pos += line[pos..].len() - line[pos..].trim_start().len();
    let (name, name_len) = parse_name(&line[pos..])?;
    pos += name_len;
    pos += line[pos..].len() - line[pos..].trim_start().len();
    let (attrs, attrs_len) = parse_attrs(&line[pos..])?;
    pos += attrs_len;
    if !line[pos..].trim().is_empty() {
        return None;
    }

    Some((name, attrs))
}

// parse directive name
fn parse_name(src: &str) -> Option<(String, usize)> {
    let mut end = 0;
    for (idx, ch) in src.char_indices() {
        let is_valid = if idx == 0 {
            ch.is_ascii_alphabetic()
        } else {
            ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'
        };

        if !is_valid {
            break;
        }
        end = idx + ch.len_utf8();
    }

    if end == 0 {
        None
    } else {
        Some((src[..end].to_owned(), end))
    }
}

// parse directive attribute
fn parse_attrs(src: &str) -> Option<(Attrs, usize)> {
    // if not start with '{' return
    if !src.starts_with('{') {
        return Some((Vec::new(), 0));
    }

    let mut attrs = Vec::new();
    // src iterator
    let mut chars = src.char_indices().skip(1);
    let mut end_pos = None;

    // get next char
    while let Some((idx, ch)) = chars.next() {
        // if find the end
        if ch == '}' {
            end_pos = Some(idx + 1);
            break;
        }
        // skip space
        if ch.is_whitespace() {
            continue;
        }

        // shorthand support: #id, .class
        if ch == '#' || ch == '.' {
            let key = if ch == '#' { "id" } else { "class" };
            let mut value = String::new();
            // view the next but do not consume it
            while let Some((_, c)) = chars.clone().next() {
                // support .class1.class2#id
                if c.is_whitespace() || c == '}' || c == '.' || c == '#' {
                    // if it's a bad shorthand
                    break;
                }

                value.push(c);
                chars.next();
            }
            attrs.push((key.to_owned(), value));
            continue;
        }

        // regular key=value
        let mut has_equals = false;

        // process key
        let mut key = String::new();
        key.push(ch);
        while let Some((_, c)) = chars.clone().next() {
            // find the end of key, key="xxx"
            if c == '=' {
                has_equals = true;
                chars.next();
                break;
            }
            // can't be split with space, ke y="xxx"
            if c.is_whitespace() || c == '}' {
                break;
            }
            key.push(c);
            chars.next();
        }

        // process value
        let mut value = String::new();
        if has_equals {
            if let Some((_, c)) = chars.next() {
                // skip quote, key="value"
                if c == '"' || c == '\'' {
                    let quote = c;
                    while let Some((_, c)) = chars.next() {
                        // quote close
                        if c == quote {
                            break;
                        }
                        // skip escape
                        if c == '\\' {
                            if let Some((_, next_c)) = chars.next() {
                                value.push(next_c);
                            }
                        } else {
                            value.push(c);
                        }
                    }
                } else {
                    // without quote, key=value
                    value.push(c);
                    while let Some((_, c)) = chars.clone().next() {
                        if c.is_whitespace() || c == '}' {
                            break;
                        }
                        value.push(c);
                        chars.next();
                    }
                }
            }
        }

        attrs.push((key, value));
    }

    end_pos.map(|pos| (attrs, pos))
}

// --- shared rendering ---

fn render_directive(
    kind: DirectiveKind,
    name: &str,
    attrs: &Attrs,
    node: DirectiveNode<'_>,
    fmt: &mut DirectiveRenderer<'_, '_>,
) {
    if let Some(render) = node.ext().get::<DirectiveRendererExt>() {
        render.0(kind, name, attrs, node, fmt);
        return;
    }

    let block = kind != DirectiveKind::Text;
    let tag = if block { "div" } else { "span" };

    if block {
        fmt.cr();
    }
    write_html_open_with(
        fmt.output,
        tag,
        node.attrs(),
        [("class", "directive"), ("class", name)]
            .into_iter()
            .chain(attrs.iter().map(|(k, v)| (k.as_str(), v.as_str()))),
    );
    fmt.contents(node.children());
    fmt.close(tag);
    if block {
        fmt.cr();
    }
}

struct DirectiveNodeRenderer;

impl NodeRenderer<TextDirective> for DirectiveNodeRenderer {
    fn render(
        &self,
        node: &Node,
        value: &TextDirective,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        render_directive(
            DirectiveKind::Text,
            &value.name,
            &value.attrs,
            DirectiveNode {
                document: context.document(),
                node,
            },
            &mut DirectiveRenderer { context, output },
        );
    }
}

impl NodeRenderer<LeafDirective> for DirectiveNodeRenderer {
    fn render(
        &self,
        node: &Node,
        value: &LeafDirective,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        render_directive(
            DirectiveKind::Leaf,
            &value.name,
            &value.attrs,
            DirectiveNode {
                document: context.document(),
                node,
            },
            &mut DirectiveRenderer { context, output },
        );
    }
}

impl NodeRenderer<ContainerDirective> for DirectiveNodeRenderer {
    fn render(
        &self,
        node: &Node,
        value: &ContainerDirective,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        render_directive(
            DirectiveKind::Container,
            &value.name,
            &value.attrs,
            DirectiveNode {
                document: context.document(),
                node,
            },
            &mut DirectiveRenderer { context, output },
        );
    }
}

// --- pub method ---

/// Register text, leaf, and container directive rules and their default renderers.
pub fn add(md: &mut MarkdownIt) {
    md.inline.add_rule::<TextDirective>();
    md.block.add_rule::<LeafDirectiveScanner>();
    md.block.add_rule::<ContainerDirectiveScanner>();
    md.add_renderer::<TextDirective, _>("html", DirectiveNodeRenderer);
    md.add_renderer::<LeafDirective, _>("html", DirectiveNodeRenderer);
    md.add_renderer::<ContainerDirective, _>("html", DirectiveNodeRenderer);
    md.add_renderer::<TextDirective, _>("text", TransparentRenderer);
    md.add_renderer::<LeafDirective, _>("text", TransparentRenderer);
    md.add_renderer::<ContainerDirective, _>("text", TransparentRenderer);
}

/// Register a custom renderer for directives matching `kind` and `name`.
///
/// Unmatched directives fall back to the default HTML renderer (see [module security note](self#security)).
pub fn add_render(
    md: &mut MarkdownIt,
    kind: DirectiveKind,
    name: impl Into<String>,
    render: DirectiveRenderFn,
) {
    md.ext
        .get_or_insert_default::<DirectiveRenderers>()
        .map
        .insert((kind, name.into()), render);
}

#[cfg(test)]
mod tests;
