//! Recursively expand [`SubstitutionRef`] nodes using [`CoreState::parse_inline`],
//! with cycle detection and depth bounding.

use markdown_it::MarkdownIt;
use markdown_it::document::{Node, NodeId, Text};
use markdown_it::parser::core::{CoreRule, CoreState};
use markdown_it::render::{NodeRenderer, RenderContext, Writer};

use super::directives::DirectivePostProcessor;
use super::sections::SectionFolder;
use crate::block::explicit::render_image_html;
use crate::inline::role_or_ref::SubstitutionRef;
use crate::options::{RstDiagnostics, SubstitutionDef, SubstitutionMap, normalize_name};

const MAX_SUBSTITUTION_DEPTH: usize = 16;

/// Inline image produced by a `.. |name| image:: ...` substitution definition.
#[derive(Debug, Clone)]
pub struct InlineImage {
    pub src: String,
    pub options: Vec<(String, String)>,
    pub default_alt: String,
}

struct InlineImageHtmlRenderer;

impl NodeRenderer<InlineImage> for InlineImageHtmlRenderer {
    fn render(
        &self,
        node: &Node,
        img: &InlineImage,
        context: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        render_image_html(
            output,
            &img.src,
            &img.options,
            &img.default_alt,
            node.attrs(),
            context,
        );
    }
}

struct InlineImageTextRenderer;

impl NodeRenderer<InlineImage> for InlineImageTextRenderer {
    fn render(
        &self,
        _: &Node,
        img: &InlineImage,
        _: &mut RenderContext<'_>,
        output: &mut Writer,
    ) {
        let alt = img
            .options
            .iter()
            .find(|(k, _)| k == "alt")
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
            .unwrap_or(&img.default_alt);
        output.write_str(alt);
    }
}

/// Core rule expanding `|name|` substitution references into freshly parsed inline nodes.
#[derive(Default)]
pub struct SubstitutionExpander;

fn trim_adjacent_whitespace(
    document: &mut markdown_it::document::Document,
    target: NodeId,
    ltrim: bool,
    rtrim: bool,
) {
    if (!ltrim && !rtrim) || document.parent(target).is_none() {
        return;
    }
    let parent = document.parent(target).unwrap();
    let siblings = document.children(parent);
    let Some(idx) = siblings.iter().position(|&id| id == target) else {
        return;
    };
    let prev_id = (ltrim && idx > 0).then(|| siblings[idx - 1]);
    let next_id = (rtrim && idx + 1 < siblings.len()).then(|| siblings[idx + 1]);

    if let Some(prev) = prev_id
        && let Some(text) = document.text(prev)
    {
        let trimmed = text.trim_end().to_owned();
        if trimmed.len() != text.len() {
            let replacement = document.create_node(Text::new(trimmed));
            document.replace_node(prev, replacement);
        }
    }
    if let Some(next) = next_id
        && let Some(text) = document.text(next)
    {
        let trimmed = text.trim_start().to_owned();
        if trimmed.len() != text.len() {
            let replacement = document.create_node(Text::new(trimmed));
            document.replace_node(next, replacement);
        }
    }
}

fn splice_replacement(
    document: &mut markdown_it::document::Document,
    target: NodeId,
    replacement: Vec<NodeId>,
) {
    if replacement.is_empty() {
        let empty = document.create_node(Text::new(""));
        document.replace_node(target, empty);
        return;
    }
    let mut iter = replacement.into_iter();
    let first = iter.next().unwrap();
    document.replace_node(target, first);
    let mut anchor = first;
    for extra in iter {
        document.insert_after(anchor, extra);
        anchor = extra;
    }
}

struct ExpandedSub {
    nodes: Vec<NodeId>,
    ltrim: bool,
    rtrim: bool,
}

fn expand_single(
    state: &mut CoreState<'_>,
    name: &str,
    stack: &mut Vec<String>,
    diagnostics: &mut Vec<String>,
) -> ExpandedSub {
    let key = normalize_name(name);
    if stack.contains(&key) {
        diagnostics.push(format!(
            "Circular substitution definition referenced: \"{name}\""
        ));
        return ExpandedSub {
            nodes: vec![state.document.create_node(Text::new(format!("|{name}|")))],
            ltrim: false,
            rtrim: false,
        };
    }
    if stack.len() >= MAX_SUBSTITUTION_DEPTH {
        diagnostics.push(format!("Substitution nesting limit exceeded: \"{name}\""));
        return ExpandedSub {
            nodes: vec![state.document.create_node(Text::new(format!("|{name}|")))],
            ltrim: false,
            rtrim: false,
        };
    }

    let def = state
        .root_ext_mut()
        .get::<SubstitutionMap>()
        .and_then(|map| map.resolve(name))
        .cloned();

    let Some(def) = def else {
        diagnostics.push(format!("Undefined substitution referenced: \"{name}\""));
        return ExpandedSub {
            nodes: vec![state.document.create_node(Text::new(format!("|{name}|")))],
            ltrim: false,
            rtrim: false,
        };
    };

    let raw = match def {
        SubstitutionDef::Replace(raw) => raw,
        SubstitutionDef::Unicode { text, ltrim, rtrim } => {
            return ExpandedSub {
                nodes: vec![state.document.create_node(Text::new(text))],
                ltrim,
                rtrim,
            };
        }
        SubstitutionDef::Image {
            src,
            options,
            default_alt,
        } => {
            return ExpandedSub {
                nodes: vec![state.document.create_node(InlineImage {
                    src,
                    options,
                    default_alt,
                })],
                ltrim: false,
                rtrim: false,
            };
        }
    };

    stack.push(key);
    let parsed = state.parse_inline(&raw);
    let mut result = Vec::with_capacity(parsed.len());
    for node in parsed {
        if let Some(nested_name) = state
            .document
            .value::<SubstitutionRef>(node)
            .map(|sub| sub.name.clone())
        {
            state.document.discard_node(node);
            result.extend(expand_single(state, &nested_name, stack, diagnostics).nodes);
        } else {
            // Also expand any `SubstitutionRef` inside nested inline containers.
            let mut nested_ids = Vec::new();
            state.document.walk(node, |child| {
                if child != node && state.document.value::<SubstitutionRef>(child).is_some() {
                    nested_ids.push(child);
                }
            });
            for child_id in nested_ids {
                if let Some(child_name) = state
                    .document
                    .value::<SubstitutionRef>(child_id)
                    .map(|sub| sub.name.clone())
                {
                    let expanded = expand_single(state, &child_name, stack, diagnostics);
                    trim_adjacent_whitespace(
                        state.document,
                        child_id,
                        expanded.ltrim,
                        expanded.rtrim,
                    );
                    splice_replacement(state.document, child_id, expanded.nodes);
                }
            }
            result.push(node);
        }
    }
    stack.pop();
    ExpandedSub {
        nodes: result,
        ltrim: false,
        rtrim: false,
    }
}

impl CoreRule for SubstitutionExpander {
    const NAMES: &'static [&'static str] = &["rst_substitutions"];

    fn run(&self, state: &mut CoreState<'_>) {
        let mut sub_ids: Vec<NodeId> = Vec::new();
        state.document.walk(state.document.root(), |id| {
            if state.document.value::<SubstitutionRef>(id).is_some() {
                sub_ids.push(id);
            }
        });
        if sub_ids.is_empty() {
            return;
        }

        let mut diagnostics = Vec::new();
        let mut stack = Vec::new();
        for id in sub_ids {
            let Some(name) = state
                .document
                .value::<SubstitutionRef>(id)
                .map(|sub| sub.name.clone())
            else {
                continue;
            };
            let expanded = expand_single(state, &name, &mut stack, &mut diagnostics);
            trim_adjacent_whitespace(state.document, id, expanded.ltrim, expanded.rtrim);
            splice_replacement(state.document, id, expanded.nodes);
        }

        if !diagnostics.is_empty() {
            let diags = state
                .root_ext_mut()
                .get_or_insert_default::<RstDiagnostics>();
            for msg in diagnostics {
                diags.push(msg);
            }
        }
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.add_rule::<SubstitutionExpander>()
        .after::<SectionFolder>()
        .before::<DirectivePostProcessor>();
    md.add_renderer::<InlineImage, _>("html", InlineImageHtmlRenderer);
    md.add_renderer::<InlineImage, _>("text", InlineImageTextRenderer);
}
