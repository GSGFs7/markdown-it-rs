use super::config::{
    InlineTargetFallback,
    LabelContext,
    LinkFactory,
    LinkOptions,
    MarkdownLinkLabel,
};
use super::reference::LinkTarget;
use super::scan::{ScanRetention, scan_candidate};
use crate::document::NodeId;
use crate::parser::inline::InlineState;
use crate::reference::ReferenceMap;

pub(super) fn link_check(
    context: &mut InlineState<'_>,
    enable_nested: bool,
    offset: usize,
    fallback: InlineTargetFallback,
) -> Option<usize> {
    let references = context.root_ext.and_then(|ext| ext.get::<ReferenceMap>());
    scan_candidate(
        context,
        offset,
        enable_nested,
        fallback,
        references,
        ScanRetention::Label,
    )
    .map(|candidate| candidate.end)
}

pub(super) fn link_run(
    state: &mut InlineState<'_>,
    enable_nested: bool,
    offset: usize,
    options: LinkOptions,
    factory: LinkFactory,
) -> Option<(Option<NodeId>, usize)> {
    // Parses [link](<to> "stuff") and other link forms (inline target or
    // reference), then parses the label as inline children.
    let references = state.root_ext.and_then(|ext| ext.get::<ReferenceMap>());
    let candidate = scan_candidate(
        state,
        offset,
        enable_nested,
        options.inline_target_fallback,
        references,
        ScanRetention::None,
    )?;
    // Reserve the reference payload before copying it or parsing the label.
    // Nested sessions share the same document budget.
    let (href, title, reserved) = match candidate.target {
        LinkTarget::Inline { href, title } => (href, title, 0),
        LinkTarget::Reference(label) => {
            let (href, title) = references?.get(&state.src[label])?;
            let bytes = href.len().saturating_add(title.map_or(0, str::len));
            state.document.reserve_reference_bytes(bytes)?;
            (Some(href.to_owned()), title.map(str::to_owned), bytes)
        }
    };

    let label_range = candidate.label_start..candidate.label_end;
    // Parse the label directly (extensions survive) before allocating the node.
    let children = match options.label_context {
        LabelContext::Independent => state.parse_child_at(
            label_range.clone(),
            0,
            crate::parser::inline::LinkContext::default(),
            |label| {
                label
                    .inline_ext
                    .insert(super::super::delimiters::EmphasisSourceBoundary);
            },
        ),
        LabelContext::NestedLink => state.parse_child_at(
            label_range.clone(),
            state.depth.saturating_add(1),
            state.links.enter_markdown_link_checked(),
            |label| {
                label.inline_ext.insert(MarkdownLinkLabel);
            },
        ),
    };
    let Some(children) = children else {
        state.document.restore_reference_bytes(reserved);
        return None;
    };
    let (source, document) = state.remaining_and_document();
    let node = factory(document, href, title, &source[label_range]);
    document.attach_children(node, children);

    Some((Some(node), candidate.end))
}
