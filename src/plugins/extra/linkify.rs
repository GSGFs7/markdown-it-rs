//! Auto-linkify bare URLs and email addresses (requires the `linkify` feature).
//!
//! By default, URLs require an explicit scheme (`https://...`) or `//`, and
//! emails (`user@example.com`) become `mailto:` links. Use [`add_with_options`]
//! with [`LinkifyOptions::fuzzy_links`] to also match schemeless domains such as
//! `example.org`.
//!
//! ```rust
//! let mut md = markdown_it::MarkdownIt::empty();
//! markdown_it::plugins::cmark::add(&mut md);
//! markdown_it::plugins::extra::linkify::add(&mut md);
//!
//! assert_eq!(
//!     md.render("visit https://example.com").trim(),
//!     r#"<p>visit <a href="https://example.com">https://example.com</a></p>"#,
//! );
//! ```

use std::any::TypeId;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use linkify::{Link, LinkKind, Linkify};

use crate::MarkdownIt;
use crate::document::{Document, NodeId, Text, TextSpecial};
use crate::links::{LinkFormatter, prepare_link_destination};
use crate::parser::core::{CoreRule, CoreState};
use crate::parser::inline::{InlineParserRule, InlineRule, InlineState};
use crate::plugins::html::anchor_delta;
use crate::render::{LinkHtmlRenderer, LinkValue, TransparentRenderer};

/// AST node representing an auto-linkified URL or email address.
#[derive(Debug)]
pub struct Linkified {
    /// Normalized target URL (e.g. `https://...` or `mailto:...`).
    pub url: String,
}

impl LinkValue for Linkified {
    fn href(&self) -> &str {
        &self.url
    }
}

/// Configuration for [`add_with_options`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinkifyOptions {
    /// Recognize URLs without an explicit scheme, such as `example.org`.
    ///
    /// Disabled by default to match `linkify-it` 6.
    pub fuzzy_links: bool,
}

impl LinkifyOptions {
    /// Create default linkification options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set whether to recognize URLs without an explicit scheme.
    pub fn with_fuzzy_links(mut self, fuzzy_links: bool) -> Self {
        self.fuzzy_links = fuzzy_links;
        self
    }
}

/// Register linkification with [`LinkifyOptions::default`].
pub fn add(md: &mut MarkdownIt) {
    add_with_options(md, LinkifyOptions::default());
}

/// Register linkification with custom [`LinkifyOptions`].
pub fn add_with_options(md: &mut MarkdownIt, options: LinkifyOptions) {
    md.ext.insert(options);
    md.add_rule::<LinkifyPrescan>()
        .before::<InlineParserRule>()
        .before_all();
    md.add_rule::<LinkifyRule>()
        .after::<InlineParserRule>()
        .before_all();
    md.inline.add_rule::<LinkifyScanner>();
    md.inline.add_rule::<LinkifyFuzzyScanner>();
    md.inline.add_rule::<LinkifyEmailScanner>();
    md.add_renderer::<Linkified, _>("html", LinkHtmlRenderer::<Linkified>::new());
    md.add_renderer::<Linkified, _>("text", TransparentRenderer);
}

/// Document-level linkification after inline parsing and emphasis cleanup.
#[derive(Default)]
pub struct LinkifyRule;

impl CoreRule for LinkifyRule {
    const NAMES: &'static [&'static str] = &["linkify"];

    fn run(&self, state: &mut CoreState<'_>) {
        let document = &mut *state.document;
        let Some(LinkifyRanges(ranges)) = document
            .node_mut(document.root())
            .ext_mut()
            .remove::<LinkifyRanges>()
        else {
            return;
        };
        let fuzzy = fuzzy_links(state.md);
        for roots in ranges {
            let roots: Vec<_> = roots
                .into_iter()
                .filter(|&id| {
                    document
                        .get_node(id)
                        .is_some_and(|node| node.parent().is_some())
                })
                .collect();
            if roots.is_empty() {
                continue;
            }
            let events = collect_linkify_events(document, &roots);
            let replacements = collect_linkify_replacements(
                document,
                &events,
                state.md.link_formatter.as_ref(),
                fuzzy,
            );
            apply_linkify_replacements(document, replacements);
        }
    }
}

/// Shared by all subranges of one inline source. Keep the detector's byte offsets.
#[derive(Debug)]
struct LinkifyPositions(Vec<Link>);

impl LinkifyPositions {
    fn containing(&self, pos: usize) -> Option<Link> {
        // Detected links are disjoint and ordered by source offset.
        let index = self.0.partition_point(|link| link.end() <= pos);
        self.0.get(index).copied().filter(|link| link.start() < pos)
    }
}

/// Ranges awaiting linkification, in completion order (children before parents).
/// Stored on the document root to keep internal markers out of the AST.
#[derive(Debug, Default)]
struct LinkifyRanges(Vec<Vec<NodeId>>);

/// Each session needs its own finish callback, even when it shares positions.
#[derive(Debug)]
struct DeferredLinkify;

/// ZST marker cached in `InlineState::inline_ext` when the active session
/// window has no `@` or `//` in non-fuzzy mode, avoiding repeated scans and
/// lazy `ScanLimitCache` allocations.
#[derive(Debug)]
struct NoLinkifyCandidates;

fn defer_linkify(state: &mut InlineState<'_>) {
    use crate::parser::inline::helpers::full_link::MarkdownLinkLabel;

    if state.inline_ext.contains::<DeferredLinkify>()
        || state.inline_ext.contains::<MarkdownLinkLabel>()
    {
        return;
    }
    state.inline_ext.insert(DeferredLinkify);
    state.on_finish(|state| {
        let nodes = state.nodes().to_vec();
        let root = state.document.root();
        state
            .document
            .node_mut(root)
            .ext_mut()
            .get_or_insert_default::<LinkifyRanges>()
            .0
            .push(nodes);
    });
}

fn collect_linkify_events(document: &Document, roots: &[NodeId]) -> Vec<(NodeId, i32)> {
    use crate::plugins::cmark::inline::autolink::Autolink;
    use crate::plugins::cmark::inline::backticks::CodeInline;
    use crate::plugins::cmark::inline::image::Image;
    use crate::plugins::cmark::inline::link::Link;
    use crate::plugins::html::html_inline::HtmlInline;

    let mut events = Vec::new();
    document.walk_pruned(
        roots,
        &mut events,
        |events, node| {
            let kind = node.type_id();
            if kind == TypeId::of::<CodeInline>()
                || kind == TypeId::of::<Link>()
                || kind == TypeId::of::<Autolink>()
                || kind == TypeId::of::<Linkified>()
                || kind == TypeId::of::<Image>()
            {
                return false;
            }
            let delta = if node.children().is_empty() {
                node.cast::<HtmlInline>()
                    .map_or(0, |html| anchor_delta(html.as_str()))
            } else {
                0
            };
            events.push((node.id(), delta));
            true
        },
        // Mark both sides of a container to preserve adjacency across inline boundaries.
        |events, node| events.push((node.id(), 0)),
    );

    events
}

type LinkifyReplacements = HashMap<NodeId, HashMap<NodeId, Vec<NodeId>>>;

fn collect_linkify_replacements(
    document: &mut Document,
    events: &[(NodeId, i32)],
    formatter: &dyn LinkFormatter,
    fuzzy: bool,
) -> LinkifyReplacements {
    let mut reverse_level = 0;
    let mut replacements: LinkifyReplacements = HashMap::new();
    for index in (0..events.len()).rev() {
        let (id, delta) = events[index];
        if delta < 0 {
            reverse_level += 1;
        } else if delta > 0 && reverse_level > 0 {
            reverse_level -= 1;
        }

        if reverse_level > 0 {
            continue;
        }

        let previous = index.checked_sub(1).map(|index| events[index].0);
        if let Some((parent, nodes)) = linkify_text_node(document, id, previous, formatter, fuzzy) {
            replacements.entry(parent).or_default().insert(id, nodes);
        }
    }
    replacements
}

fn linkify_text_node(
    document: &mut Document,
    id: NodeId,
    previous: Option<NodeId>,
    formatter: &dyn LinkFormatter,
    fuzzy: bool,
) -> Option<(NodeId, Vec<NodeId>)> {
    let node = document.node(id);
    let text = node.cast::<Text>()?;

    let links = scan_positions(text.as_str(), fuzzy);
    if links.is_empty() {
        return None;
    }

    let parent = node.parent()?;
    let content = text.as_str().to_owned();
    let preceded_by_special = previous.is_some_and(|id| document.node(id).is::<TextSpecial>());
    let mut nodes = Vec::new();
    let mut end = 0;
    for found in links {
        if found.start() == 0 && preceded_by_special {
            continue;
        }

        let url = &content[found.start()..found.end()];
        let mode = if found.kind() == LinkKind::Email {
            LinkifyMode::Email
        } else if url.contains("://") {
            LinkifyMode::Scheme
        } else {
            LinkifyMode::Fuzzy
        };
        let Some(link) = prepare_link(formatter, mode, url) else {
            continue;
        };

        if found.start() > end {
            let node = document.create_node(Text::from_str(&content[end..found.start()]));
            nodes.push(node);
        }

        // Splitting an existing text node invalidates its source map, so the
        // generated nodes carry no map instead of a guessed sub-range.
        let node = create_linkified(
            document,
            link,
            #[cfg(feature = "sourcemap")]
            None,
        );
        nodes.push(node);
        end = found.end();
    }

    if nodes.is_empty() {
        return None;
    }

    if end < content.len() {
        let node = document.create_node(Text::from_str(&content[end..]));
        nodes.push(node);
    }
    Some((parent, nodes))
}

fn apply_linkify_replacements(document: &mut Document, replacements: LinkifyReplacements) {
    for (parent, replacements) in replacements {
        document.rewrite_children(parent, |document, children| {
            rebuild_linkified_children(document, children, replacements);
        });
    }
}

// As in JS core linkify, size the result once and copy each sibling once.
// Arena nodes are grouped by parent because emphasis creates nested arrays.
fn rebuild_linkified_children(
    document: &mut Document,
    children: &mut Vec<NodeId>,
    mut replacements: HashMap<NodeId, Vec<NodeId>>,
) {
    let extra: usize = replacements.values().map(|nodes| nodes.len() - 1).sum();
    let old_children = std::mem::replace(children, Vec::with_capacity(children.len() + extra));
    for child in old_children {
        if let Some(nodes) = replacements.remove(&child) {
            children.extend(nodes);
            document.discard_node(child);
        } else {
            children.push(child);
        }
    }
    debug_assert!(replacements.is_empty());
}

#[derive(Debug, Clone, Copy)]
struct LinkifyState {
    postprocess: bool,
    fuzzy_links: bool,
}

fn fuzzy_links(md: &MarkdownIt) -> bool {
    md.ext
        .get::<LinkifyOptions>()
        .is_some_and(|options| options.fuzzy_links)
}

#[doc(hidden)]
#[derive(Default)]
pub struct LinkifyPrescan;
impl CoreRule for LinkifyPrescan {
    const NAMES: &'static [&'static str] = &["linkify_prescan"];

    fn run(&self, state: &mut CoreState<'_>) {
        let config = LinkifyState {
            postprocess: state.md.has_rule::<LinkifyRule>(),
            fuzzy_links: fuzzy_links(state.md),
        };
        state.root_ext_mut().insert(config);
    }
}

/// Non-fuzzy URLs require `//` and email addresses (including `mailto:`) require `@`.
fn has_non_fuzzy_candidate(source: &str) -> bool {
    source.contains('@') || source.contains("//")
}

fn scan_positions(source: &str, fuzzy_links: bool) -> Vec<Link> {
    // Check each inline source because core rules may synthesize new content.
    if !fuzzy_links && !has_non_fuzzy_candidate(source) {
        return Vec::new();
    }
    Linkify::new().links_with_fuzzy(source, fuzzy_links)
}

#[derive(Debug, Clone, Copy)]
enum LinkifyMode {
    /// URL with an explicit scheme (`http://example.com/path`).
    Scheme,
    /// URL without a scheme (`example.com`) or with `//`.
    Fuzzy,
    /// Email address (`user@example.com`).
    Email,
}

impl LinkifyMode {
    fn can_run_inline(self, state: &InlineState<'_>, config: &LinkifyState) -> bool {
        state.links.link_level <= 0
            && match self {
                Self::Scheme => state.remaining().starts_with("://"),
                Self::Fuzzy => config.fuzzy_links,
                Self::Email => false,
            }
    }

    fn injected_prefix(self, url: &str) -> Option<&'static str> {
        match self {
            Self::Email if !starts_with_ascii_case_insensitive(url, "mailto:") => Some("mailto:"),
            Self::Fuzzy if !url.starts_with("//") => Some("http://"),
            _ => None,
        }
    }
}

#[doc(hidden)]
pub struct LinkifyScanner;

#[doc(hidden)]
pub struct LinkifyFuzzyScanner;

#[doc(hidden)]
pub struct LinkifyEmailScanner;

// Boundary scans must not consume or rewind linkify spans.
impl InlineRule for LinkifyScanner {
    const MARKER: char = ':';
    const NAMES: &'static [&'static str] = &["linkify"];

    fn check(_: &mut InlineState<'_>) -> Option<usize> {
        None
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        run_candidate(state, LinkifyMode::Scheme)
    }
}

impl InlineRule for LinkifyFuzzyScanner {
    const MARKER: char = '.';
    const NAMES: &'static [&'static str] = &["linkify_fuzzy"];

    fn check(_: &mut InlineState<'_>) -> Option<usize> {
        None
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        run_candidate(state, LinkifyMode::Fuzzy)
    }
}

impl InlineRule for LinkifyEmailScanner {
    const MARKER: char = '@';
    const NAMES: &'static [&'static str] = &["linkify_email"];

    fn check(_: &mut InlineState<'_>) -> Option<usize> {
        None
    }

    fn run(state: &mut InlineState<'_>) -> Option<(Option<NodeId>, usize)> {
        run_candidate(state, LinkifyMode::Email)
    }
}

// --- runner ---

struct PreparedLink {
    href: String,
    label: String,
}

/// Build the destination and label for a bare URL or email.
///
/// markdown-it's linkify normalizes the label from the full destination and
/// then removes the scheme it injected (`mailto:` / `http://`), which differs
/// from autolinks that normalize the text as written.
fn prepare_link(
    formatter: &dyn LinkFormatter,
    mode: LinkifyMode,
    url: &str,
) -> Option<PreparedLink> {
    let injected_prefix = mode.injected_prefix(url);
    let source = match injected_prefix {
        Some(prefix) => Cow::Owned(format!("{prefix}{url}")),
        None => Cow::Borrowed(url),
    };
    let href = prepare_link_destination(formatter, &source)?;
    let mut label = formatter.normalize_link_text(&source);
    if let Some(prefix) = injected_prefix
        && starts_with_ascii_case_insensitive(&label, prefix)
    {
        label.drain(..prefix.len());
    }

    Some(PreparedLink { href, label })
}

fn scan_candidate(
    state: &InlineState<'_>,
    mode: LinkifyMode,
    detected: Option<Link>,
) -> Option<Range<usize>> {
    let pos = state.pos;
    let trailing = state.trailing_text();
    let range = match mode {
        LinkifyMode::Scheme => {
            debug_assert!(state.remaining().starts_with("://"));
            let start = pos - find_scheme_len(&state.src, pos, trailing.len())?;
            // Reuse an exact scheme match only for the same source window.
            // A child may end inside the URL, and the prescan can miss
            // schemes after a failed protocol-relative prefix (//https://).
            let url = match detected {
                Some(link)
                    if link.start() == start
                        && link.kind() == LinkKind::Url
                        && state.pos_max == state.src.len() =>
                {
                    link.as_str(&state.src)
                }
                _ => {
                    let source = &state.src[start..state.pos_max];
                    Linkify::new().match_at_start(source)?.as_str(source)
                }
            };
            // Leave trailing asterisks for emphasis.
            start..start + url.trim_end_matches('*').len()
        }
        LinkifyMode::Fuzzy => {
            let link = detected?;
            if link.kind() == LinkKind::Email || link.end() > state.pos_max {
                return None;
            }
            let url = link.as_str(&state.src);
            // Protocol-relative links wait for emphasis cleanup.
            if url.starts_with("//") || url.contains("://") {
                return None;
            }
            link.start()..link.end()
        }
        // A later closing HTML anchor may protect this email.
        LinkifyMode::Email => return None,
    };

    let rewind = pos - range.start;
    if rewind > trailing.len() || trailing[..trailing.len() - rewind].ends_with('\\') {
        return None;
    }
    debug_assert_eq!(
        &trailing[trailing.len() - rewind..],
        &state.src[range.start..pos]
    );
    Some(range)
}

fn create_linkified(
    document: &mut Document,
    link: PreparedLink,
    #[cfg(feature = "sourcemap")] map: Option<crate::common::sourcemap::SourcePos>,
) -> NodeId {
    let inner = document.create_node(TextSpecial::from_same(link.label, "autolink"));

    #[cfg(feature = "sourcemap")]
    document.node_mut(inner).set_srcmap(map);

    let node = document.create_node(Linkified { url: link.href });
    document.push_child(node, inner);
    node
}

fn run_candidate(
    state: &mut InlineState<'_>,
    mode: LinkifyMode,
) -> Option<(Option<NodeId>, usize)> {
    use crate::parser::inline::helpers::full_link::MarkdownLinkLabel;

    if state.inline_ext.contains::<NoLinkifyCandidates>() {
        return None;
    }

    let config = state.root_ext?.get::<LinkifyState>()?;
    let inline = mode.can_run_inline(state, config);
    if !inline
        && (!config.postprocess
            || state.inline_ext.contains::<DeferredLinkify>()
            || state.inline_ext.contains::<MarkdownLinkLabel>())
    {
        return None;
    }

    let scheme = matches!(mode, LinkifyMode::Scheme);
    let detected = if scheme && !config.postprocess {
        None
    } else {
        let needs_preflight = !config.fuzzy_links
            && !state
                .shared_ext_if_init()
                .is_some_and(|ext| ext.contains::<LinkifyPositions>());
        if needs_preflight {
            let window = &state.src[state.pos_min..state.pos_max];
            #[cfg(test)]
            tests::PREFLIGHTS.set(tests::PREFLIGHTS.get() + 1);
            if !has_non_fuzzy_candidate(window) {
                state.inline_ext.insert(NoLinkifyCandidates);
                return None;
            }
        }
        let mut cache = state.shared_ext();
        let positions = cache.get_or_insert_with(|| {
            #[cfg(test)]
            tests::INLINE_SCANS.set(tests::INLINE_SCANS.get() + 1);
            LinkifyPositions(scan_positions(&state.src, config.fuzzy_links))
        });
        if positions.0.is_empty() && (!scheme || !inline) {
            return None;
        }
        let defer = config.postprocess && !positions.0.is_empty();
        let detected = if inline {
            positions.containing(state.pos)
        } else {
            None
        };
        drop(cache);
        // Even a failed match may need a retry after raw HTML anchors.
        if defer {
            defer_linkify(state);
        }
        if !inline {
            return None;
        }
        detected
    };
    let candidate = scan_candidate(state, mode, detected)?;
    let link = prepare_link(
        state.markdown_it().link_formatter.as_ref(),
        mode,
        &state.src[candidate.clone()],
    )?;

    #[cfg(feature = "sourcemap")]
    let srcmap = state.get_map(candidate.start, candidate.end);
    let node = create_linkified(
        state.document,
        link,
        #[cfg(feature = "sourcemap")]
        srcmap,
    );
    state.pop_trailing_text(state.pos - candidate.start);
    state.pos = candidate.start;

    Some((Some(node), candidate.len()))
}

// --- helper ---

fn starts_with_ascii_case_insensitive(input: &str, prefix: &str) -> bool {
    input
        .get(..prefix.len())
        .is_some_and(|actual| actual.eq_ignore_ascii_case(prefix))
}

fn find_scheme_len(src: &str, pos: usize, trailing_len: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    // look back at most 10 chars. avoid ReDoS
    let min = pos.saturating_sub(10.min(trailing_len));
    let mut start = pos;

    while start > min {
        let byte = bytes[start - 1];
        if byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.') {
            start -= 1;
        } else {
            break;
        }
    }

    if start == pos || !bytes[start].is_ascii_alphabetic() {
        return None;
    }

    Some(pos - start)
}

#[cfg(all(test, feature = "linkify"))]
mod tests;
