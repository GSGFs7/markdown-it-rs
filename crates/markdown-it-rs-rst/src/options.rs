//! Configuration, registries, and per-document state for the `.rst` plugin.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use markdown_it::MarkdownIt;
use markdown_it::document::{Document, Node, NodeId};
use markdown_it::render::{RenderContext, Writer};

/// Configuration options for the `.rst` parser and renderer.
#[derive(Debug, Clone)]
pub struct RstOptions {
    /// HTML heading level assigned to the first encountered section style (`1..=6`).
    pub initial_header_level: u8,
    /// Wrap headings and their following content in `<section>` elements.
    pub wrap_sections: bool,
    /// Default role used for bare `` `interpreted text` `` without `:role:`.
    pub default_role: String,
    /// Allow `.. raw:: html` directives and derived `.. role:: name(raw)` `:format: html`
    /// roles to emit unescaped HTML. Disabled by default for safety.
    pub raw_enabled: bool,
}

impl Default for RstOptions {
    fn default() -> Self {
        Self {
            initial_header_level: 1,
            wrap_sections: true,
            default_role: "title-reference".to_owned(),
            raw_enabled: false,
        }
    }
}

/// Non-fatal diagnostic collected in `root_ext` while parsing a `.rst` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RstDiagnostic {
    pub message: String,
}

/// Diagnostics collected during a single `.rst` parse.
#[derive(Debug, Default, Clone)]
pub struct RstDiagnostics(pub Vec<RstDiagnostic>);

impl RstDiagnostics {
    pub fn push(&mut self, message: impl Into<String>) {
        self.0.push(RstDiagnostic {
            message: message.into(),
        });
    }
}

/// Custom renderer callback for a named `.rst` directive.
pub type DirectiveRenderFn =
    Arc<dyn Fn(&DirectiveData, &Node, &mut RenderContext<'_>, &mut Writer) + Send + Sync>;

/// Parsed metadata for a `.rst` directive (`.. name:: args`).
#[derive(Debug, Clone)]
pub struct DirectiveData {
    pub name: String,
    pub argument: String,
    pub options: Vec<(String, String)>,
    /// Raw body text (preserved for directives such as `code-block` or `raw`).
    pub raw_body: Option<String>,
}

/// Registry of custom directive renderers stored on [`MarkdownIt::ext`].
#[derive(Default)]
pub struct DirectiveRegistry {
    renderers: HashMap<String, DirectiveRenderFn>,
}

impl fmt::Debug for DirectiveRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectiveRegistry")
            .field("count", &self.renderers.len())
            .finish()
    }
}

impl DirectiveRegistry {
    /// Register a custom HTML renderer for a directive name (case-insensitive).
    pub fn register<F>(&mut self, name: impl AsRef<str>, render: F)
    where
        F: Fn(&DirectiveData, &Node, &mut RenderContext<'_>, &mut Writer) + Send + Sync + 'static,
    {
        self.renderers
            .insert(name.as_ref().to_ascii_lowercase(), Arc::new(render));
    }

    pub(crate) fn get(&self, name: &str) -> Option<&DirectiveRenderFn> {
        self.renderers.get(&name.to_ascii_lowercase())
    }
}

/// Custom renderer callback for a named `.rst` role (`` :role:`text` ``).
pub type RoleRenderFn = Arc<dyn Fn(&str, &str, &mut Writer) + Send + Sync>;

/// Registry of custom role renderers stored on [`MarkdownIt::ext`].
#[derive(Default)]
pub struct RoleRegistry {
    renderers: HashMap<String, RoleRenderFn>,
}

impl fmt::Debug for RoleRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoleRegistry")
            .field("count", &self.renderers.len())
            .finish()
    }
}

impl RoleRegistry {
    /// Register a custom HTML renderer for a role name (case-insensitive).
    pub fn register<F>(&mut self, name: impl AsRef<str>, render: F)
    where
        F: Fn(&str, &str, &mut Writer) + Send + Sync + 'static,
    {
        self.renderers
            .insert(name.as_ref().to_ascii_lowercase(), Arc::new(render));
    }

    pub(crate) fn get(&self, name: &str) -> Option<&RoleRenderFn> {
        self.renderers.get(&name.to_ascii_lowercase())
    }
}

/// Register a custom HTML renderer for a `.rst` directive name.
pub fn add_directive_renderer<F>(md: &mut MarkdownIt, name: impl AsRef<str>, render: F)
where
    F: Fn(&DirectiveData, &Node, &mut RenderContext<'_>, &mut Writer) + Send + Sync + 'static,
{
    md.ext
        .get_or_insert_default::<DirectiveRegistry>()
        .register(name, render);
}

/// Register a custom HTML renderer for a `.rst` role name.
pub fn add_role_renderer<F>(md: &mut MarkdownIt, name: impl AsRef<str>, render: F)
where
    F: Fn(&str, &str, &mut Writer) + Send + Sync + 'static,
{
    md.ext
        .get_or_insert_default::<RoleRegistry>()
        .register(name, render);
}

/// Normalize a `.rst` reference/target name (collapse whitespace and lowercase).
pub(crate) fn normalize_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut in_ws = false;
    for ch in name.trim().chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            in_ws = false;
        }
    }
    out
}

/// Convert a heading/target title into a simple HTML `id` slug.
pub(crate) fn slugify(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_dash = false;
    for ch in text.trim().chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[derive(Debug, Clone)]
enum TargetValue {
    Direct(String),
    Indirect(String),
}

/// Detect whether an explicit target value is an indirect reference (`foo_` or `` `foo bar`_ ``).
fn parse_indirect_target(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if let Some(inner) = trimmed.strip_prefix('`').and_then(|s| s.strip_suffix("`_")) {
        let name = inner.trim();
        return (!name.is_empty()).then(|| normalize_name(name));
    }
    if let Some(word) = trimmed.strip_suffix('_')
        && !word.is_empty()
        && !word.contains("://")
        && !word.contains('/')
        && !word.contains('#')
        && !word.contains(char::is_whitespace)
    {
        return Some(normalize_name(word));
    }
    None
}

/// Hyperlink target table collected during block/section parsing and resolved in core pass.
#[derive(Debug, Default)]
pub(crate) struct TargetMap {
    targets: HashMap<String, TargetValue>,
    pending_chain: Vec<String>,
    pending_chain_end_line: Option<usize>,
    anonymous: Vec<String>,
    anon_cursor: usize,
}

impl TargetMap {
    pub(crate) fn push_chained(&mut self, name: &str, end_line: usize) {
        let key = normalize_name(name);
        if !key.is_empty() {
            self.pending_chain.push(key);
            self.pending_chain_end_line = Some(end_line);
        }
    }

    pub(crate) fn pending_chain_end_line(&self) -> Option<usize> {
        self.pending_chain_end_line
    }

    pub(crate) fn clear_pending_chain(&mut self) {
        self.pending_chain.clear();
        self.pending_chain_end_line = None;
    }

    pub(crate) fn define_explicit(&mut self, name: &str, url: String) {
        let value = match parse_indirect_target(&url) {
            Some(target) => TargetValue::Indirect(target),
            None => TargetValue::Direct(url),
        };
        let key = normalize_name(name);
        if !key.is_empty() {
            self.targets.insert(key, value.clone());
        }
        for chained in self.pending_chain.drain(..) {
            self.targets.insert(chained, value.clone());
        }
        self.pending_chain_end_line = None;
    }

    pub(crate) fn define_implicit(&mut self, name: &str, fragment: String) {
        let key = normalize_name(name);
        if !key.is_empty() {
            self.targets
                .entry(key)
                .or_insert(TargetValue::Direct(fragment));
        }
    }

    pub(crate) fn define_anonymous(&mut self, url: String) {
        if !url.is_empty() {
            for chained in self.pending_chain.drain(..) {
                self.targets
                    .insert(chained, TargetValue::Direct(url.clone()));
            }
            self.pending_chain_end_line = None;
            self.anonymous.push(url);
        }
    }

    pub(crate) fn has_defined(&self, name: &str) -> bool {
        self.targets.contains_key(&normalize_name(name))
    }

    pub(crate) fn resolve(&self, name: &str) -> Option<&str> {
        let mut current = normalize_name(name);
        for _ in 0..16 {
            match self.targets.get(&current)? {
                TargetValue::Direct(url) => return Some(url.as_str()),
                TargetValue::Indirect(next) => current = next.clone(),
            }
        }
        None
    }

    pub(crate) fn next_anonymous(&mut self) -> Option<&str> {
        let url = self.anonymous.get(self.anon_cursor)?;
        self.anon_cursor += 1;
        Some(url.as_str())
    }
}

/// Entry stored for a `.rst` footnote or citation definition.
#[derive(Debug, Clone)]
pub(crate) struct FootnoteEntry {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) is_citation: bool,
}

const FOOTNOTE_SYMBOLS: &[&str] = &["*", "†", "‡", "§", "¶", "#", "♠", "♥", "♦", "♣"];

/// Footnote and citation definitions collected during block parsing.
#[derive(Debug, Default)]
pub(crate) struct FootnoteMap {
    named: HashMap<String, FootnoteEntry>,
    auto_num_queue: Vec<FootnoteEntry>,
    auto_num_cursor: usize,
    auto_sym_queue: Vec<FootnoteEntry>,
    auto_sym_cursor: usize,
    used_numbers: Vec<usize>,
    next_auto_num: usize,
    next_auto_sym: usize,
}

impl FootnoteMap {
    fn allocate_number(&mut self) -> usize {
        if self.next_auto_num == 0 {
            self.next_auto_num = 1;
        }
        while self.used_numbers.contains(&self.next_auto_num) {
            self.next_auto_num += 1;
        }
        let n = self.next_auto_num;
        self.used_numbers.push(n);
        self.next_auto_num += 1;
        n
    }

    fn allocate_symbol(&mut self) -> String {
        let idx = self.next_auto_sym;
        self.next_auto_sym += 1;
        let sym = FOOTNOTE_SYMBOLS[idx % FOOTNOTE_SYMBOLS.len()];
        let repeat = idx / FOOTNOTE_SYMBOLS.len() + 1;
        sym.repeat(repeat)
    }

    /// Two-pass footnote & citation assignment:
    /// 1. Reserve all explicit manual numeric footnotes (`.. [1]`, `.. [2]`, ...).
    /// 2. Assign auto-numbered (`[#]`, `[#name]`), symbol (`[*]`), and citation labels
    ///    in document order without colliding with manual numbers.
    pub(crate) fn finalize_definitions(
        &mut self,
        defs: &[(NodeId, String)],
    ) -> Vec<(NodeId, FootnoteEntry)> {
        let mut results: Vec<Option<(NodeId, FootnoteEntry)>> = vec![None; defs.len()];

        // Pass 1: explicit numeric footnotes take precedence.
        for (idx, (id, raw_label)) in defs.iter().enumerate() {
            let trimmed = raw_label.trim();
            if !trimmed.is_empty()
                && trimmed.bytes().all(|b| b.is_ascii_digit())
                && let Ok(n) = trimmed.parse::<usize>()
            {
                if !self.used_numbers.contains(&n) {
                    self.used_numbers.push(n);
                }
                let entry = FootnoteEntry {
                    id: format!("fn-{n}"),
                    label: trimmed.to_owned(),
                    is_citation: false,
                };
                self.named.insert(trimmed.to_owned(), entry.clone());
                results[idx] = Some((*id, entry));
            }
        }

        // Pass 2: auto-numbered, symbol, and citation definitions in document order.
        for (idx, (id, raw_label)) in defs.iter().enumerate() {
            if results[idx].is_some() {
                continue;
            }
            let trimmed = raw_label.trim();
            let entry = if trimmed == "#" {
                let n = self.allocate_number();
                let entry = FootnoteEntry {
                    id: format!("fn-{n}"),
                    label: n.to_string(),
                    is_citation: false,
                };
                self.auto_num_queue.push(entry.clone());
                entry
            } else if let Some(auto_name) = trimmed.strip_prefix('#')
                && !auto_name.is_empty()
            {
                let n = self.allocate_number();
                let slug = slugify(auto_name);
                let fn_id = if slug.is_empty() {
                    format!("fn-{n}")
                } else {
                    slug
                };
                let entry = FootnoteEntry {
                    id: fn_id,
                    label: n.to_string(),
                    is_citation: false,
                };
                self.named
                    .insert(format!("#{}", normalize_name(auto_name)), entry.clone());
                self.named.insert(normalize_name(auto_name), entry.clone());
                entry
            } else if trimmed == "*" {
                let sym = self.allocate_symbol();
                let fn_id = format!("fn-sym-{}", self.next_auto_sym);
                let entry = FootnoteEntry {
                    id: fn_id,
                    label: sym,
                    is_citation: false,
                };
                self.auto_sym_queue.push(entry.clone());
                entry
            } else {
                let slug = slugify(trimmed);
                let cit_id = format!("cit-{}", if slug.is_empty() { "ref" } else { &slug });
                let entry = FootnoteEntry {
                    id: cit_id,
                    label: trimmed.to_owned(),
                    is_citation: true,
                };
                self.named.insert(normalize_name(trimmed), entry.clone());
                entry
            };
            results[idx] = Some((*id, entry));
        }

        results.into_iter().flatten().collect()
    }

    pub(crate) fn resolve(&mut self, raw_label: &str) -> Option<FootnoteEntry> {
        let trimmed = raw_label.trim();
        if trimmed == "#" {
            let entry = self.auto_num_queue.get(self.auto_num_cursor)?.clone();
            self.auto_num_cursor += 1;
            return Some(entry);
        }
        if trimmed == "*" {
            let entry = self.auto_sym_queue.get(self.auto_sym_cursor)?.clone();
            self.auto_sym_cursor += 1;
            return Some(entry);
        }
        if let Some(auto_name) = trimmed.strip_prefix('#') {
            return self
                .named
                .get(&format!("#{}", normalize_name(auto_name)))
                .cloned();
        }
        self.named.get(&normalize_name(trimmed)).cloned()
    }
}

/// Dynamic role defined via `.. role:: custom(base)`.
#[derive(Debug, Clone)]
pub(crate) struct DynamicRole {
    pub(crate) base: String,
    pub(crate) class: String,
    pub(crate) format: Option<String>,
}

/// Custom derived roles defined in the document via `.. role::`.
#[derive(Debug, Default)]
pub(crate) struct DynamicRoleMap {
    roles: HashMap<String, DynamicRole>,
}

impl DynamicRoleMap {
    pub(crate) fn define(
        &mut self,
        name: &str,
        base: String,
        class: String,
        format: Option<String>,
    ) {
        let key = name.trim().to_ascii_lowercase();
        if !key.is_empty() {
            self.roles.insert(
                key,
                DynamicRole {
                    base,
                    class,
                    format,
                },
            );
        }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&DynamicRole> {
        self.roles.get(&name.to_ascii_lowercase())
    }
}

/// Parsed body of a substitution definition (`.. |name| replace:: / unicode:: / image::`).
#[derive(Debug, Clone)]
pub(crate) enum SubstitutionDef {
    Replace(String),
    Unicode {
        text: String,
        ltrim: bool,
        rtrim: bool,
    },
    Image {
        src: String,
        options: Vec<(String, String)>,
        default_alt: String,
    },
}

/// Substitution definitions (`.. |name| ...::`) collected during block parsing.
#[derive(Debug, Default)]
pub(crate) struct SubstitutionMap {
    exact: HashMap<String, SubstitutionDef>,
    folded: HashMap<String, SubstitutionDef>,
}

impl SubstitutionMap {
    pub(crate) fn define(&mut self, name: &str, def: SubstitutionDef) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        self.exact.insert(trimmed.to_owned(), def.clone());
        self.folded.entry(normalize_name(trimmed)).or_insert(def);
    }

    pub(crate) fn resolve(&self, name: &str) -> Option<&SubstitutionDef> {
        let trimmed = name.trim();
        self.exact
            .get(trimmed)
            .or_else(|| self.folded.get(&normalize_name(trimmed)))
    }
}

/// Tracks a pending literal block triggered by a preceding `::` paragraph.
#[derive(Debug, Default)]
pub(crate) struct PendingLiteral {
    pub(crate) target: Option<(NodeId, usize)>,
}

/// Extract plain text from a node's descendants (used for heading slugs and implicit targets).
pub(crate) fn collect_plain_text(document: &Document, id: NodeId) -> String {
    let mut out = String::new();
    document.walk(id, |child| {
        if let Some(text) = document.text(child) {
            out.push_str(text);
        } else if let Some(special) = document.value::<markdown_it::document::TextSpecial>(child) {
            out.push_str(special.content());
        } else if let Some(lit) = document.value::<crate::inline::literal::InlineLiteral>(child) {
            out.push_str(&lit.content);
        } else if let Some(role) = document.value::<crate::inline::role_or_ref::RstRole>(child) {
            out.push_str(&role.text);
        } else if let Some(link) = document.value::<crate::inline::role_or_ref::RstLink>(child) {
            if let Some(text) = &link.text {
                out.push_str(text);
            }
        } else if let Some(pref) =
            document.value::<crate::inline::role_or_ref::PendingReference>(child)
        {
            out.push_str(&pref.text);
        } else if let Some(target) =
            document.value::<crate::inline::role_or_ref::InlineTarget>(child)
        {
            out.push_str(&target.text);
        } else if let Some(num) = document.value::<crate::block::section::SectionNumber>(child) {
            out.push_str(&num.text);
        }
    });
    out
}
