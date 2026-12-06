//! Populate `.. contents::` directives with a nested table of contents.

use markdown_it::MarkdownIt;
use markdown_it::document::NodeId;
use markdown_it::parser::core::{CoreRule, CoreState};

use super::references::ReferenceResolver;
use super::sections::SectionFolder;
use crate::block::explicit::Directive;
use crate::block::list::{BulletList, ListItem};
use crate::block::section::{Heading, Section};
use crate::inline::role_or_ref::RstLink;
use crate::options::collect_plain_text;

/// Core rule populating `.. contents::` directives from document sections.
#[derive(Default)]
pub struct ContentsBuilder;

struct TocEntry {
    level: u8,
    id: String,
    title: String,
}

fn collect_toc_entries(
    document: &markdown_it::document::Document,
    scope: NodeId,
    skip_direct_heading: bool,
) -> Vec<TocEntry> {
    let mut entries = Vec::new();
    document.walk(scope, |id| {
        if let Some(heading) = document.value::<Heading>(id) {
            if skip_direct_heading && document.parent(id) == Some(scope) {
                return;
            }
            let level = heading.level;
            let title = collect_plain_text(document, id);
            let target_id = document
                .parent(id)
                .and_then(|parent| document.value::<Section>(parent))
                .map(|sec| sec.id.clone())
                .or_else(|| {
                    document
                        .node(id)
                        .attrs()
                        .iter()
                        .find(|(k, _)| k == "id")
                        .map(|(_, v)| v.clone())
                })
                .unwrap_or_default();
            if !target_id.is_empty() {
                entries.push(TocEntry {
                    level,
                    id: target_id,
                    title,
                });
            }
        }
    });
    entries
}

fn enclosing_section(document: &markdown_it::document::Document, mut id: NodeId) -> Option<NodeId> {
    while let Some(parent) = document.parent(id) {
        if document.value::<Section>(parent).is_some() {
            return Some(parent);
        }
        id = parent;
    }
    None
}

fn build_toc_tree(
    document: &mut markdown_it::document::Document,
    parent: NodeId,
    entries: &[TocEntry],
    max_depth: Option<u8>,
) {
    let Some(min_level) = entries.iter().map(|e| e.level).min() else {
        return;
    };

    let root_ul = document.create_node(BulletList { marker: '*' });
    document.push_child(parent, root_ul);
    // Stack of `(heading_level, ul_node, last_li_node)`.
    let mut stack: Vec<(u8, NodeId, Option<NodeId>)> = vec![(min_level, root_ul, None)];

    for entry in entries {
        let rel_depth = entry.level.saturating_sub(min_level) + 1;
        if let Some(limit) = max_depth
            && rel_depth > limit
        {
            continue;
        }

        while stack.len() > 1 && stack.last().unwrap().0 > entry.level {
            stack.pop();
        }

        if entry.level > stack.last().unwrap().0
            && let Some(parent_li) = stack.last().unwrap().2
        {
            let nested_ul = document.create_node(BulletList { marker: '*' });
            document.push_child(parent_li, nested_ul);
            stack.push((entry.level, nested_ul, None));
        }

        let li = document.create_node(ListItem);
        let link = document.create_node(RstLink {
            href: format!("#{}", entry.id),
            text: Some(entry.title.clone()),
        });
        document.push_child(li, link);

        let top = stack.last_mut().unwrap();
        document.push_child(top.1, li);
        top.2 = Some(li);
    }
}

impl CoreRule for ContentsBuilder {
    const NAMES: &'static [&'static str] = &["rst_contents"];

    fn run(&self, state: &mut CoreState<'_>) {
        let mut contents_nodes: Vec<(NodeId, Option<u8>, bool)> = Vec::new();
        state.document.walk(state.document.root(), |id| {
            if let Some(dir) = state.document.value::<Directive>(id)
                && dir.data.name == "contents"
                && state.document.children(id).is_empty()
            {
                let depth = dir
                    .data
                    .options
                    .iter()
                    .find(|(k, _)| k == "depth")
                    .and_then(|(_, v)| v.trim().parse::<u8>().ok());
                let is_local = dir.data.options.iter().any(|(k, _)| k == "local");
                contents_nodes.push((id, depth, is_local));
            }
        });
        if contents_nodes.is_empty() {
            return;
        }

        let global_entries = collect_toc_entries(state.document, state.document.root(), false);

        for (node_id, depth, is_local) in contents_nodes {
            if is_local {
                let scope = enclosing_section(state.document, node_id)
                    .unwrap_or_else(|| state.document.root());
                let skip_own = scope != state.document.root();
                let local_entries = collect_toc_entries(state.document, scope, skip_own);
                if !local_entries.is_empty() {
                    build_toc_tree(state.document, node_id, &local_entries, depth);
                }
            } else if !global_entries.is_empty() {
                build_toc_tree(state.document, node_id, &global_entries, depth);
            }
        }
    }
}

pub fn add(md: &mut MarkdownIt) {
    md.add_rule::<ContentsBuilder>()
        .after::<SectionFolder>()
        .after::<ReferenceResolver>();
}
