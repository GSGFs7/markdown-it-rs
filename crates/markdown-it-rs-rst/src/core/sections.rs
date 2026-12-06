//! Fold flat [`Heading`] blocks into nested [`Section`] containers and register
//! implicit heading hyperlink targets.

use std::collections::HashSet;

use markdown_it::MarkdownIt;
use markdown_it::document::NodeId;
use markdown_it::parser::core::{CoreRule, CoreState};
use markdown_it::parser::inline::InlineParserRule;

use crate::block::explicit::{Directive, PendingClass, TargetAnchor};
use crate::block::section::{Heading, Section, SectionNumber};
use crate::options::{RstOptions, TargetMap, collect_plain_text, slugify};

struct SectnumConfig {
    depth: Option<usize>,
    start: usize,
    prefix: String,
    suffix: String,
}

fn extract_sectnum_config(dir: &Directive) -> SectnumConfig {
    let find = |k: &str| {
        dir.data
            .options
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    };
    let depth = find("depth").and_then(|v| v.trim().parse::<usize>().ok());
    let start = find("start")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(1);
    let prefix = find("prefix").unwrap_or("").to_owned();
    let suffix = find("suffix").unwrap_or("").to_owned();
    SectnumConfig {
        depth,
        start,
        prefix,
        suffix,
    }
}

fn apply_sectnum(document: &mut markdown_it::document::Document, cfg: &SectnumConfig) {
    let mut heading_ids: Vec<(NodeId, u8)> = Vec::new();
    document.walk(document.root(), |id| {
        if let Some(h) = document.value::<Heading>(id) {
            heading_ids.push((id, h.level));
        }
    });
    if heading_ids.is_empty() {
        return;
    }

    let min_level = heading_ids.iter().map(|&(_, lvl)| lvl).min().unwrap_or(1);
    let mut counters: Vec<usize> = Vec::new();

    for (heading_id, level) in heading_ids {
        let depth_idx = usize::from(level.saturating_sub(min_level));
        if let Some(max_depth) = cfg.depth
            && depth_idx + 1 > max_depth
        {
            continue;
        }
        if counters.len() > depth_idx + 1 {
            counters.truncate(depth_idx + 1);
        }
        while counters.len() < depth_idx {
            counters.push(1);
        }
        if counters.len() == depth_idx {
            let init = if depth_idx == 0 { cfg.start } else { 1 };
            counters.push(init);
        } else {
            counters[depth_idx] += 1;
        }

        let joined = counters
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(".");
        let text = format!("{}{}{} ", cfg.prefix, joined, cfg.suffix);
        let num_node = document.create_node(SectionNumber { text });
        if let Some(&first_child) = document.children(heading_id).first() {
            document.insert_before(first_child, num_node);
        } else {
            document.push_child(heading_id, num_node);
        }
    }
}

/// Core rule that folds flat headings into nested `<section>` nodes and registers
/// implicit heading targets.
#[derive(Default)]
pub struct SectionFolder;

fn unique_slug(base: String, used: &mut HashSet<String>) -> String {
    if base.is_empty() || used.insert(base.clone()) {
        return base;
    }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base}-{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        suffix += 1;
    }
}

impl CoreRule for SectionFolder {
    const NAMES: &'static [&'static str] = &["rst_sections"];

    fn run(&self, state: &mut CoreState<'_>) {
        let wrap_sections = state
            .markdown_it()
            .ext
            .get::<RstOptions>()
            .is_none_or(|opts| opts.wrap_sections);

        let root = state.document.root();
        let children = state.document.take_children(root);
        let mut stack: Vec<(u8, NodeId)> = Vec::new();
        let mut pending_markers: Vec<NodeId> = Vec::new();
        let mut used_ids = HashSet::new();
        let mut implicit_targets: Vec<(String, String)> = Vec::new();

        for child in children {
            if state.document.value::<TargetAnchor>(child).is_some()
                || state.document.value::<PendingClass>(child).is_some()
            {
                pending_markers.push(child);
                continue;
            }

            if let Some(level) = state.document.value::<Heading>(child).map(|h| h.level) {
                let title = collect_plain_text(state.document, child);
                let id = unique_slug(slugify(&title), &mut used_ids);
                if !id.is_empty() {
                    implicit_targets.push((title, format!("#{id}")));
                }

                if wrap_sections {
                    while stack
                        .last()
                        .is_some_and(|&(open_level, _)| open_level >= level)
                    {
                        stack.pop();
                    }
                    let parent = stack.last().map_or(root, |&(_, id)| id);
                    for marker in pending_markers.drain(..) {
                        state.document.push_child(parent, marker);
                    }
                    let section = state.document.create_node(Section { level, id });
                    state.document.push_child(parent, section);
                    state.document.push_child(section, child);
                    stack.push((level, section));
                } else {
                    for marker in pending_markers.drain(..) {
                        state.document.push_child(root, marker);
                    }
                    if !id.is_empty() {
                        state
                            .document
                            .node_mut(child)
                            .attrs_mut()
                            .push(("id".into(), id));
                    }
                    state.document.push_child(root, child);
                }
            } else {
                let parent = if wrap_sections {
                    stack.last().map_or(root, |&(_, id)| id)
                } else {
                    root
                };
                for marker in pending_markers.drain(..) {
                    state.document.push_child(parent, marker);
                }
                state.document.push_child(parent, child);
            }
        }

        if !pending_markers.is_empty() {
            let parent = if wrap_sections {
                stack.last().map_or(root, |&(_, id)| id)
            } else {
                root
            };
            for marker in pending_markers {
                state.document.push_child(parent, marker);
            }
        }

        if !implicit_targets.is_empty() {
            let targets = state.root_ext_mut().get_or_insert_default::<TargetMap>();
            for (title, fragment) in implicit_targets {
                targets.define_implicit(&title, fragment);
            }
        }

        // Handle `.. sectnum::` / `.. section-numbering::` directives anywhere in the document.
        let mut sectnum_nodes: Vec<(NodeId, SectnumConfig)> = Vec::new();
        state.document.walk(root, |id| {
            if let Some(dir) = state.document.value::<Directive>(id)
                && matches!(dir.data.name.as_str(), "sectnum" | "section-numbering")
            {
                sectnum_nodes.push((id, extract_sectnum_config(dir)));
            }
        });
        if let Some((_, cfg)) = sectnum_nodes.last() {
            apply_sectnum(state.document, cfg);
        }
        for (id, _) in sectnum_nodes {
            state.document.remove_node(id);
        }
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.add_rule::<SectionFolder>().after::<InlineParserRule>();
}
